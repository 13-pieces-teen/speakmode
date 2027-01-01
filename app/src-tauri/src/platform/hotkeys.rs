//! Tap policy around handy-keys. Physical downs, AltGr/native combinations and
//! long holds remain available. Only a recognized standalone Alt/Win tap's
//! release is replaced by an ordered mask + equivalent release batch.
use super::{PlatformError, Result};
use handy_keys::{Hotkey, Key, KeyEvent};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};

#[derive(Debug, Clone)]
pub enum HotkeyEvent {
    Ready,
    Toggle(Instant),
    Command(Instant, &'static str),
    Captured(String),
    LifecycleReset(String),
    Unavailable(String),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CommandBinding { pub slot: &'static str, pub version: u64 }

impl CommandBinding {
    pub fn resolve(self, preferences: &crate::core::Preferences) -> Option<&str> {
        if preferences.version != self.version { return None; }
        preferences.command_shortcuts.get(self.slot).map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HotkeyIntent {
    pub at: Instant,
    pub lifecycle_epoch: u64,
    pub command: Option<CommandBinding>,
}

/// One consumer preserves physical gesture order even when startup or stop
/// inspection yields. Intent time is retained instead of using dequeue time.
pub(crate) async fn process_hotkey_queue<F, Fut>(mut queue: tokio::sync::mpsc::Receiver<HotkeyIntent>, mut dispatch: F)
where F: FnMut(HotkeyIntent) -> Fut, Fut: std::future::Future<Output=()> {
    while let Some(intent)=queue.recv().await { dispatch(intent).await; }
}

/// Key shortcuts fire on a fresh physical down; modifier-only shortcuts wait
/// for an independent tap so Alt/Win combinations retain their native meaning.
pub struct ShortcutTap {
    shortcut: Hotkey,
    started: Option<Instant>,
    cancelled: bool,
    held: HashSet<Key>,
    // Reconciled releases may clear unrelated keys without rearming a held command.
    command_latches: HashSet<Key>,
    maximum: Duration,
}

impl ShortcutTap {
    pub fn new(shortcut: Hotkey, maximum: Duration) -> Self {
        Self { shortcut, started: None, cancelled: false, held: HashSet::new(), command_latches: HashSet::new(), maximum }
    }
    pub fn reset(&mut self) {
        self.started = None;
        self.cancelled = false;
        // Policy changes and cancel-driven hook refresh can happen while the
        // trigger is still held. Only a real release may re-arm that key.
    }
    fn feed_observed(&mut self, event: KeyEvent, origin: handy_keys::KeyOrigin, now: Instant) -> bool {
        if origin == handy_keys::KeyOrigin::Reconciled {
            if let Some(key) = event.key {
                // A confirmed missing release of another key must not clear
                // the trigger latch. For the trigger itself, keep the latch
                // until physical up: a subsequent down could be autorepeat.
                if !event.is_key_down && Some(key) != self.shortcut.key { self.held.remove(&key); }
            }
            // Native Alt/Win menu masking cancels on compensation too; its
            // modifier-only gesture must not outlive that cancellation.
            if event.changed_modifier.is_some() || self.shortcut.key.is_none() { self.reset(); }
            return false;
        }
        self.feed(event, now)
    }
    fn observe_without_trigger(&mut self, event: KeyEvent) {
        self.reset();
        if let Some(key) = event.key {
            if !event.is_key_down { self.command_latches.remove(&key); }
            if event.is_key_down { self.held.insert(key); } else { self.held.remove(&key); }
        }
    }
    /// Only enabled physical events enter this path. The main tap still sees
    /// every key, so using a combination cancels any pending modifier-only tap.
    fn physical_gesture(&mut self, event: KeyEvent, now: Instant) -> Option<HotkeyEvent> {
        let fresh = event.is_key_down && self.held.is_empty();
        if self.feed_observed(event, handy_keys::KeyOrigin::Physical, now) {
            return Some(HotkeyEvent::Toggle(now));
        }
        if !fresh { return None; }
        let slot = crate::core::command_slot(event.key, event.modifiers)?;
        self.command_latches.insert(event.key?).then_some(HotkeyEvent::Command(now, slot))
    }
    pub fn feed(&mut self, event: KeyEvent, now: Instant) -> bool {
        let was_held = event.key.is_some_and(|k| self.held.contains(&k));
        if let Some(key) = event.key {
            if !event.is_key_down { self.command_latches.remove(&key); }
            if event.is_key_down { self.held.insert(key); } else { self.held.remove(&key); }
        }
        let match_mods = self.shortcut.modifiers.matches(event.modifiers);
        if self.shortcut.key.is_some() {
            return event.key == self.shortcut.key && event.is_key_down && !was_held
                && match_mods && self.held.len() == 1;
        } else if event.changed_modifier.is_some() {
            // Only a physical change to Fn can start or finish a standalone
            // Fn tap. Other modifiers can carry the same flag on macOS.
            #[cfg(target_os = "macos")]
            if self.shortcut.modifiers == handy_keys::Modifiers::FN
                && event.changed_modifier != Some(handy_keys::Modifiers::FN) {
                self.reset();
                return false;
            }
            if event.is_key_down && match_mods && self.started.is_none() {
                self.started = Some(now);
                self.cancelled = !self.held.is_empty();
            } else if self.started.is_some() && !event.is_key_down && event.modifiers.is_empty() {
                let valid = self.started.take().is_some_and(|start| now.duration_since(start) <= self.maximum)
                    && !self.cancelled;
                self.cancelled = false;
                return valid;
            } else if self.started.is_some() && !match_mods && event.is_key_down {
                self.cancelled = true;
            }
        } else if self.started.is_some() {
            self.cancelled = true;
        }
        false
    }
}

enum Command {
    Refresh(UpdateAck),
    Replace(Hotkey, UpdateAck),
    Capture(bool, UpdateAck),
    Enable(bool, UpdateAck),
    Reset,
}
enum UpdateState { Pending, Completed(std::result::Result<(), String>), Cancelled }
struct UpdateAck { signal: Sender<()>, state: Arc<Mutex<UpdateState>> }
impl UpdateAck {
    fn apply(&self, update: impl FnOnce() -> std::result::Result<(), String>) {
        if let Ok(mut state) = self.state.lock() {
            if matches!(*state, UpdateState::Pending) {
                *state = UpdateState::Completed(update());
                let _ = self.signal.try_send(());
            }
        }
    }
}

/// Even failed startup can own a live native resource thread. The desktop must
/// retain `owner` and retry shutdown until its join ACK; an error is not release.
#[derive(Debug)]
pub struct HotkeyStartError {
    pub error: PlatformError,
    pub owner: Option<HotkeyService>,
}
impl HotkeyStartError {
    pub fn into_parts(self) -> (PlatformError, Option<HotkeyService>) {
        (self.error, self.owner)
    }
}
impl std::fmt::Display for HotkeyStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}
impl std::error::Error for HotkeyStartError {}

pub struct HotkeyService {
    control: Sender<Command>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    ready: bool,
}
impl std::fmt::Debug for HotkeyService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HotkeyService")
            .field("ready", &self.ready)
            .field("stopping", &self.stopping.load(Ordering::SeqCst))
            .field("owner_released", &self.owner_released())
            .finish_non_exhaustive()
    }
}

impl HotkeyService {
    /// `maximum_tap` is an engineering parameter to validate on actual keyboards.
    /// No global hooks are started until the caller explicitly invokes start.
    /// Run startup off the UI/Inner lock. Its readiness wait is bounded, but a
    /// timeout returns the owner of cleanup that may still be blocked in Win32.
    pub fn start(shortcut: &str, maximum_tap: Duration,
        callback: impl Fn(HotkeyEvent) + Send + 'static)
        -> std::result::Result<Self, HotkeyStartError> {
        let shortcut = parse_shortcut(shortcut)
            .map_err(|error| HotkeyStartError { error, owner: None })?;
        Self::start_worker(Duration::from_secs(6), move |rx, stop, ready| {
            run(shortcut, maximum_tap, rx, stop, ready, callback)
        })
    }
    fn start_worker(readiness_deadline: Duration,
        runner: impl FnOnce(Receiver<Command>, Arc<AtomicBool>,
            Sender<std::result::Result<(), String>>) + Send + 'static)
        -> std::result::Result<Self, HotkeyStartError> {
        let (tx, rx) = bounded(8);
        let (ready_tx, ready_rx) = bounded(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopping);
        let worker = thread::Builder::new().name("speakmode-hotkeys".into())
            .spawn(move || runner(rx, stop, ready_tx))
            .map_err(|e| HotkeyStartError {
                error: PlatformError::Unavailable(e.to_string()), owner: None,
            })?;
        // Construct before waiting: every path after spawn returns its actual
        // JoinHandle, including readiness disconnect and an already-finished owner.
        let mut owner = Self { control: tx, stopping, worker: Some(worker), ready: false };
        let error = match ready_rx.recv_timeout(readiness_deadline) {
            Ok(Ok(())) => { owner.ready = true; return Ok(owner); },
            Ok(Err(error)) => PlatformError::Unavailable(error),
            Err(RecvTimeoutError::Timeout) => PlatformError::Timeout("hook readiness"),
            Err(RecvTimeoutError::Disconnected) => PlatformError::Disconnected,
        };
        owner.stopping.store(true, Ordering::SeqCst);
        Err(HotkeyStartError { error, owner: Some(owner) })
    }
    /// Read-only observation of the real thread. A stop request is not release;
    /// shutdown still joins it and reports a panic instead of claiming normal ACK.
    pub fn owner_released(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn available(&self) -> bool { self.require_running().is_ok() }
    fn require_running(&self) -> Result<()> {
        if !self.ready || self.stopping.load(Ordering::SeqCst) || self.owner_released() {
            Err(PlatformError::Disconnected)
        } else { Ok(()) }
    }
    pub fn replace_shortcut(&self, text: &str) -> Result<String> {
        let shortcut = parse_shortcut(text)?;
        self.ack(|ack| Command::Replace(shortcut, ack))?;
        Ok(shortcut.to_handy_string())
    }
    pub fn set_capture(&self, capture: bool) -> Result<()> { self.ack(|ack| Command::Capture(capture, ack)) }
    pub fn suspend(&self) -> Result<()> { self.ack(|ack| Command::Enable(false, ack)) }
    /// Core may resume only after its own resource/delivery cleanup gate passes.
    pub fn resume(&self) -> Result<()> { self.ack(|ack| Command::Enable(true, ack)) }
    pub fn reset(&self) -> Result<()> {
        self.require_running()?;
        self.control.send_timeout(Command::Reset, Duration::from_secs(1)).map_err(|_| PlatformError::Disconnected)
    }
    pub fn refresh(&self) -> Result<()> { self.ack(Command::Refresh) }
    #[cfg(test)]
    pub(crate) fn test_shortcut_setup_service() -> Self {
        Self::start_worker(Duration::from_secs(1), |rx, stopping, ready| {
            ready.send(Ok(())).unwrap();
            while !stopping.load(Ordering::SeqCst) {
                match rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(Command::Capture(_, ack) | Command::Replace(_, ack)) => ack.apply(|| Ok(())),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                    _ => panic!("unexpected shortcut setup command"),
                }
            }
        }).unwrap()
    }
    #[cfg(test)]
    pub(crate) fn test_refresh_service(refresh: impl Fn() -> std::result::Result<(), String> + Send + 'static) -> Self {
        Self::start_worker(Duration::from_secs(1), move |rx, stopping, ready| {
            ready.send(Ok(())).unwrap();
            while !stopping.load(Ordering::SeqCst) {
                match rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(Command::Refresh(ack)) => ack.apply(&refresh),
                    Err(RecvTimeoutError::Timeout) => {},
                    Err(RecvTimeoutError::Disconnected) => break,
                    _ => panic!("unexpected test hotkey command"),
                }
            }
        }).unwrap()
    }
    fn ack(&self, make: impl FnOnce(UpdateAck) -> Command) -> Result<()> {
        self.require_running()?;
        let (tx, rx) = bounded(1);
        let state = Arc::new(Mutex::new(UpdateState::Pending));
        self.control.send_timeout(make(UpdateAck { signal: tx, state: Arc::clone(&state) }), Duration::from_secs(1)).map_err(|_| PlatformError::Disconnected)?;
        let _ = rx.recv_timeout(Duration::from_secs(1));
        let mut state = state.lock().map_err(|_| PlatformError::Unavailable("shortcut update aborted".into()))?;
        match &*state {
            UpdateState::Completed(result) => result.clone().map_err(PlatformError::Unavailable),
            UpdateState::Pending => { *state = UpdateState::Cancelled; Err(PlatformError::Timeout("shortcut update")) },
            UpdateState::Cancelled => Err(PlatformError::Timeout("shortcut update")),
        }
    }
    pub fn shutdown(&mut self, deadline: Duration) -> Result<()> {
        self.ready = false;
        self.stopping.store(true, Ordering::SeqCst);
        let start = Instant::now();
        if let Some(worker) = &self.worker {
            while !worker.is_finished() {
                if start.elapsed() >= deadline { return Err(PlatformError::Timeout("hook shutdown")); }
                thread::sleep(Duration::from_millis(5));
            }
        }
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| PlatformError::Unavailable("hook owner panicked during shutdown".into()))?;
        }
        Ok(())
    }
}
impl Drop for HotkeyService {
    // Nonblocking safety intent only. Callers must retain failed-start and
    // timed-out owners until shutdown ACK; Drop cannot promise resource release.
    fn drop(&mut self) { self.stopping.store(true, Ordering::SeqCst); }
}

pub fn parse_shortcut(text: &str) -> Result<Hotkey> {
    let hotkey = text.parse::<Hotkey>().map_err(|e| PlatformError::Invalid(e.to_string()))?;
    if matches!(hotkey.key, Some(Key::MouseLeft | Key::MouseRight | Key::MouseMiddle | Key::MouseX1 | Key::MouseX2)) {
        return Err(PlatformError::Invalid("MVP shortcut must be a keyboard gesture".into()));
    }
    Ok(hotkey)
}

#[cfg(windows)]
fn run(shortcut: Hotkey, maximum: Duration, control: Receiver<Command>, stopping: Arc<AtomicBool>,
    ready: Sender<std::result::Result<(), String>>, callback: impl Fn(HotkeyEvent)) {
    use handy_keys::{KeyOrigin, Lifecycle, ObservedEvent, KeyboardListener, StandaloneTapMaskControl};
    let menu_mask=StandaloneTapMaskControl::default();
    let listener = match KeyboardListener::new_observed_with_tap_mask(menu_mask.clone()) {
        Ok(listener) => listener,
        Err(error) => { let _ = ready.send(Err(error.to_string())); return; },
    };
    if stopping.load(Ordering::SeqCst) { return; }
    let mut tap = ShortcutTap::new(shortcut, maximum);
    let mut enabled = true;
    let mut hook_available = true;
    let mut capture = false;
    let mut recorded: Option<Hotkey> = None;
    menu_mask.configure(Some(shortcut),maximum);
    let _ = ready.send(Ok(()));
    callback(HotkeyEvent::Ready);
    while !stopping.load(Ordering::SeqCst) {
        while let Ok(command) = control.try_recv() {
            match command {
                Command::Refresh(ack) => ack.apply(|| {
                    if !enabled || capture || !hook_available { return Err("keyboard hook recovery is unavailable".into()); }
                    let request = menu_mask.request_hook_refresh();
                    let deadline = Instant::now() + Duration::from_millis(750);
                    let succeeded = loop {
                        if let Some(result) = menu_mask.hook_refresh_result(request) { break result; }
                        if Instant::now() >= deadline { return Err("keyboard hook recovery timed out".into()); }
                        thread::sleep(Duration::from_millis(5));
                    };
                    if !succeeded { return Err("keyboard hook reinstall failed".into()); }
                    tap.reset(); recorded = None; menu_mask.reset(); Ok(())
                }),
                Command::Replace(shortcut, ack) => {
                    ack.apply(|| {
                        if hook_available {
                            tap.shortcut = shortcut; tap.reset();
                            menu_mask.configure((enabled&&!capture).then_some(shortcut),maximum);
                            Ok(())
                        }
                        else { Err("keyboard hook is unavailable".into()) }
                    });
                },
                Command::Capture(value, ack) => ack.apply(|| {
                    capture = value; recorded = None; tap.reset();
                    menu_mask.configure((enabled&&hook_available&&!capture).then_some(tap.shortcut),maximum);Ok(())
                }),
                Command::Enable(value, ack) => {
                    ack.apply(|| {
                        if value && !hook_available { Err("keyboard hook is unavailable".into()) }
                        else {
                            enabled = value; tap.reset();
                            menu_mask.configure((enabled&&hook_available&&!capture).then_some(tap.shortcut),maximum);Ok(())
                        }
                    });
                },
                Command::Reset => {tap.reset();menu_mask.reset();},
            }
        }
        match listener.recv_observed_timeout(Duration::from_millis(10)) {
            Ok(ObservedEvent::Lifecycle(lifecycle)) => {
                tap.reset(); recorded = None;menu_mask.disable();
                if matches!(lifecycle, Lifecycle::Locked | Lifecycle::Suspended | Lifecycle::HooksUnavailable) { enabled = false; }
                if lifecycle == Lifecycle::HooksUnavailable { hook_available = false; }
                if lifecycle == Lifecycle::HooksReinstalled { hook_available = true; }
                callback(HotkeyEvent::LifecycleReset(format!("{lifecycle:?}")));
                if lifecycle == Lifecycle::HooksUnavailable { callback(HotkeyEvent::Unavailable("hook reinstall failed".into())); }
            },
            Ok(ObservedEvent::Key { event, origin: KeyOrigin::Reconciled, at }) => { tap.feed_observed(event, KeyOrigin::Reconciled, at); recorded = None;menu_mask.reset(); },
            Ok(ObservedEvent::Key { event, origin: KeyOrigin::Physical, .. }) if capture => {
                // Capture a complete gesture and keep recording Toggle disabled.
                tap.observe_without_trigger(event);
                if event.is_key_down {
                    if let Ok(value) = event.as_hotkey() { recorded = Some(value); }
                } else if event.modifiers.is_empty() && event.key.is_none() ||
                    !event.is_key_down && recorded.is_some_and(|r| r.key == event.key && r.key.is_some()) {
                    if let Some(value) = recorded.take() {
                        if parse_shortcut(&value.to_handy_string()).is_ok() { callback(HotkeyEvent::Captured(value.to_handy_string())); }
                    }
                }
            },
            Ok(ObservedEvent::Key { event, origin: KeyOrigin::Physical, at }) if enabled => {
                if let Some(gesture) = tap.physical_gesture(event, at) {
                    if !matches!(gesture, HotkeyEvent::Toggle(_)) || tap.shortcut.key.is_some() || !unrelated_key_is_held() {
                        callback(gesture);
                    }
                }
            },
            Ok(ObservedEvent::Key { event, origin: KeyOrigin::Physical, .. }) => tap.observe_without_trigger(event),
            Err(handy_keys::Error::Timeout) => {},
            Err(error) => { callback(HotkeyEvent::Unavailable(error.to_string())); break; },
        }
    }
    menu_mask.disable();
}

#[cfg(windows)]
fn unrelated_key_is_held() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // Include keys held before hook startup; modifier-only tapping must not
    // appear independent simply because their down event predates the listener.
    // The observer's inert mask is synthetic bookkeeping, never another held
    // physical key. It may still be queued when the gesture worker wakes.
    (0x01..=0xFE).filter(|vk| !matches!(*vk, 0x10..=0x12 | 0x5B..=0x5C | 0xA0..=0xA5 | 0xE8))
        .any(|vk| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn run(_: Hotkey, _: Duration, _: Receiver<Command>, _: Arc<AtomicBool>,
    ready: Sender<std::result::Result<(), String>>, _: impl Fn(HotkeyEvent)) {
    let _ = ready.send(Err("Windows is the MVP target".into()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use handy_keys::Modifiers;
    fn modifier(modifiers: Modifiers, changed: Modifiers, down: bool) -> KeyEvent {
        KeyEvent { modifiers, key: None, is_key_down: down, changed_modifier: Some(changed) }
    }
    fn key(value: Key, modifiers: Modifiers, down: bool) -> KeyEvent {
        KeyEvent { modifiers, key: Some(value), is_key_down: down, changed_modifier: None }
    }
    fn tap() -> ShortcutTap { ShortcutTap::new("alt_right".parse().unwrap(), Duration::from_secs(1)) }
    #[test]
    #[cfg(target_os = "macos")]
    fn standalone_fn_only_toggles_on_a_short_clean_release() {
        use Modifiers as M;
        let hotkey = parse_shortcut("fn").unwrap();
        assert_eq!(hotkey.to_handy_string(), "fn");
        let mut tap = ShortcutTap::new(hotkey, Duration::from_millis(400));
        let down = modifier(M::FN, M::FN, true);
        let up = modifier(M::empty(), M::FN, false);
        let t = Instant::now();
        let end = t + Duration::from_millis(100);
        for _ in 0..2 {
            assert!(tap.physical_gesture(down, t).is_none());
            assert!(matches!(tap.physical_gesture(up, end), Some(HotkeyEvent::Toggle(_))));
            assert!(tap.physical_gesture(up, end).is_none());
        }
        tap.physical_gesture(down, t);
        assert!(tap.physical_gesture(up, t + Duration::from_secs(1)).is_none());
        tap.physical_gesture(down, t);
        tap.reset();
        assert!(tap.physical_gesture(up, end).is_none());
        for other in [Key::K, Key::F2] {
            tap.physical_gesture(down, t);
            tap.physical_gesture(key(other, M::FN, true), t);
            tap.physical_gesture(key(other, M::FN, false), t);
            assert!(tap.physical_gesture(up, end).is_none());
        }
        tap.physical_gesture(down, t);
        tap.physical_gesture(KeyEvent { key: None, modifiers: M::FN, changed_modifier: None, is_key_down: true }, t);
        assert!(tap.physical_gesture(up, end).is_none());
        tap.physical_gesture(down, t);
        tap.physical_gesture(modifier(M::SHIFT_LEFT | M::FN, M::SHIFT_LEFT, true), t);
        tap.physical_gesture(modifier(M::FN, M::SHIFT_LEFT, false), t);
        assert!(tap.physical_gesture(up, end).is_none());
        // Fn flags on other keys must not start a standalone gesture.
        tap.physical_gesture(modifier(M::FN, M::SHIFT_LEFT, true), t);
        assert!(tap.physical_gesture(up, end).is_none());
    }

    #[test]
    fn command_shortcuts_accept_only_fresh_exact_physical_chords() {
        use Modifiers as M;
        let now = Instant::now();
        let mut tap = tap();
        let combo = M::SHIFT_RIGHT | M::CTRL_LEFT;
        for (trigger, slot) in [(Key::F1,"F1"), (Key::F8,"F8")] {
            let down = key(trigger, combo, true);
            let up = key(trigger, combo, false);
            assert!(matches!(tap.physical_gesture(down, now), Some(HotkeyEvent::Command(_, k)) if k == slot));
            assert!(tap.physical_gesture(down, now).is_none());
            tap.reset();
            assert!(!tap.feed_observed(up, handy_keys::KeyOrigin::Reconciled, now));
            assert!(tap.physical_gesture(down, now).is_none());
            assert!(tap.physical_gesture(up, now).is_none());
            tap.observe_without_trigger(down); // pressed during capture or suspension
            assert!(tap.physical_gesture(down, now).is_none());
            tap.observe_without_trigger(up);
            assert!(matches!(tap.physical_gesture(down, now), Some(HotkeyEvent::Command(_, _))));
            tap.physical_gesture(up, now);
        }
        for (trigger, mods) in [(Key::F9, combo), (Key::F1, M::CTRL_LEFT), (Key::F1, combo | M::OPT_LEFT)] {
            assert!(tap.physical_gesture(key(trigger, mods, true), now).is_none());
            assert!(tap.physical_gesture(key(trigger, mods, false), now).is_none());
        }
        tap.physical_gesture(key(Key::K, combo, true), now);
        assert!(tap.physical_gesture(key(Key::F1, combo, true), now).is_none());
        let mut primary = ShortcutTap::new("ctrl+shift+f1".parse().unwrap(), Duration::from_secs(1));
        assert!(matches!(primary.physical_gesture(key(Key::F1, combo, true), now), Some(HotkeyEvent::Toggle(_))));
    }
    #[test]
    fn all_configured_shortcuts_emit_one_toggle_per_press_and_release() {
        use handy_keys::Modifiers as M;
        let cases=[
            ("f8",vec![key(Key::F8,M::empty(),true),key(Key::F8,M::empty(),false)]),
            ("f9",vec![key(Key::F9,M::empty(),true),key(Key::F9,M::empty(),false)]),
            ("ctrl+k",vec![modifier(M::CTRL_LEFT,M::CTRL_LEFT,true),key(Key::K,M::CTRL_LEFT,true),key(Key::K,M::CTRL_LEFT,false),modifier(M::empty(),M::CTRL_LEFT,false)]),
            ("alt_right",vec![modifier(M::OPT_RIGHT,M::OPT_RIGHT,true),modifier(M::empty(),M::OPT_RIGHT,false)]),
            ("shift_right",vec![modifier(M::SHIFT_RIGHT,M::SHIFT_RIGHT,true),modifier(M::empty(),M::SHIFT_RIGHT,false)]),
        ];
        let start=Instant::now();
        for (shortcut,events) in cases {
            let mut tap=ShortcutTap::new(shortcut.parse().unwrap(),Duration::from_secs(1));
            for round in 0..3 {
                let toggles=events.iter().enumerate().filter(|(index,event)|tap.feed(**event,start+Duration::from_millis(round*200+*index as u64*10))).count();
                assert_eq!(toggles,1,"{shortcut}, round {round}");
            }
        }
    }
    #[test]
    fn f8_recovers_after_an_unrelated_key_release_is_lost_between_recordings() {
        use handy_keys::KeyOrigin::{Physical, Reconciled};
        let mut tap = ShortcutTap::new("f8".parse().unwrap(), Duration::from_secs(1));
        let n = Instant::now();
        // The first recording starts and stops normally.
        for _ in 0..2 {
            assert!(tap.feed_observed(key(Key::F8, Modifiers::empty(), true), Physical, n));
            assert!(!tap.feed_observed(key(Key::F8, Modifiers::empty(), false), Physical, n));
        }
        tap.feed_observed(key(Key::A, Modifiers::empty(), true), Physical, n);
        // Another hook/desktop can consume A-up. Reconciliation cancels that
        // old hold, without interpreting its release as a recording toggle.
        assert!(!tap.feed_observed(key(Key::A, Modifiers::empty(), false), Reconciled, n));
        for _ in 0..10 {
            assert!(tap.feed_observed(key(Key::F8, Modifiers::empty(), true), Physical, n));
            assert!(!tap.feed_observed(key(Key::F8, Modifiers::empty(), false), Physical, n));
        }
    }
    #[test]
    fn a_reconciled_trigger_release_blocks_repeats_until_a_physical_release() {
        use handy_keys::KeyOrigin::{Physical, Reconciled};
        let mut tap = ShortcutTap::new("f8".parse().unwrap(), Duration::from_secs(1));
        let n = Instant::now();
        assert!(tap.feed_observed(key(Key::F8, Modifiers::empty(), true), Physical, n));
        assert!(!tap.feed_observed(key(Key::F8, Modifiers::empty(), false), Reconciled, n));
        for ms in [30,500,1500,5000] {
            assert!(!tap.feed_observed(key(Key::F8, Modifiers::empty(), true), Physical, n+Duration::from_millis(ms)));
        }
        assert!(!tap.feed_observed(key(Key::F8, Modifiers::empty(), false), Physical, n));
        assert!(tap.feed_observed(key(Key::F8, Modifiers::empty(), true), Physical, n));
        assert!(!tap.feed_observed(key(Key::F8, Modifiers::empty(), false), Physical, n));
    }
    #[test]
    fn ordinary_keys_start_immediately_and_holds_of_any_length_emit_only_once() {
        let n=Instant::now();
        for shortcut in ["f8","f9","ctrl+k"] {
            let parsed:Hotkey=shortcut.parse().unwrap();let trigger=parsed.key.unwrap();let mods=parsed.modifiers;
            let mut tap=ShortcutTap::new(parsed,Duration::from_secs(1));
            assert!(tap.feed(key(trigger,mods,true),n),"{shortcut} fires at down");
            for ms in [1,30,500,1001,1500,10_000] {
                assert!(!tap.feed(key(trigger,mods,true),n+Duration::from_millis(ms)),"{shortcut} repeat {ms}");
            }
            assert!(!tap.feed(key(trigger,mods,false),n+Duration::from_secs(11)));
            assert!(tap.feed(key(trigger,mods,true),n+Duration::from_secs(12)));
        }
    }
    #[test]
    fn unrelated_reconciliation_and_cancel_refresh_do_not_rearm_a_held_trigger() {
        use handy_keys::KeyOrigin::{Physical,Reconciled};
        let mut tap=ShortcutTap::new("f8".parse().unwrap(),Duration::from_secs(1));let n=Instant::now();
        assert!(tap.feed_observed(key(Key::F8,Modifiers::empty(),true),Physical,n));
        tap.feed_observed(key(Key::A,Modifiers::empty(),true),Physical,n);
        tap.feed_observed(key(Key::A,Modifiers::empty(),false),Reconciled,n);
        assert!(tap.held.contains(&Key::F8));assert!(!tap.held.contains(&Key::A));
        // A rapid second key-down cancels the recording before its key-up.
        // Hook refresh, policy replacement and capture ACKs must retain this latch.
        for _ in 0..3 {
            tap.reset();
            assert!(!tap.feed_observed(key(Key::F8,Modifiers::empty(),true),Physical,n));
        }
        assert!(!tap.feed_observed(key(Key::F8,Modifiers::empty(),false),Physical,n));
        assert!(tap.feed_observed(key(Key::F8,Modifiers::empty(),true),Physical,n));
    }
    #[test]
    fn an_invalid_chord_cannot_become_a_valid_press_on_autorepeat() {
        let n=Instant::now();
        let mut tap=ShortcutTap::new("f8".parse().unwrap(),Duration::from_secs(1));
        tap.feed(key(Key::A,Modifiers::empty(),true),n);
        assert!(!tap.feed(key(Key::F8,Modifiers::empty(),true),n));
        tap.feed(key(Key::A,Modifiers::empty(),false),n);
        assert!(!tap.feed(key(Key::F8,Modifiers::empty(),true),n));
        assert!(!tap.feed(key(Key::F8,Modifiers::empty(),false),n));
        assert!(tap.feed(key(Key::F8,Modifiers::empty(),true),n));
        let mut tap=ShortcutTap::new("ctrl+k".parse().unwrap(),Duration::from_secs(1));
        assert!(!tap.feed(key(Key::K,Modifiers::empty(),true),n));
        tap.feed(modifier(Modifiers::CTRL_LEFT,Modifiers::CTRL_LEFT,true),n);
        assert!(!tap.feed(key(Key::K,Modifiers::CTRL_LEFT,true),n));
        tap.feed(key(Key::K,Modifiers::CTRL_LEFT,false),n);
        assert!(tap.feed(key(Key::K,Modifiers::CTRL_LEFT,true),n));
    }
    #[test]
    fn disabled_and_capture_events_keep_repeat_latches_balanced_across_enable() {
        let n=Instant::now();let mut tap=ShortcutTap::new("f8".parse().unwrap(),Duration::from_secs(1));
        tap.observe_without_trigger(key(Key::F8,Modifiers::empty(),true));
        tap.reset();
        assert!(!tap.feed(key(Key::F8,Modifiers::empty(),true),n));
        assert!(!tap.feed(key(Key::F8,Modifiers::empty(),false),n));
        assert!(tap.feed(key(Key::F8,Modifiers::empty(),true),n));
        tap.observe_without_trigger(key(Key::F8,Modifiers::empty(),false));
        tap.reset();
        assert!(tap.feed(key(Key::F8,Modifiers::empty(),true),n));
    }
    #[test]
    fn modifier_only_gestures_do_not_outlive_native_menu_mask_reconciliation() {
        let n=Instant::now();let mut tap=tap();
        assert!(!tap.feed(modifier(Modifiers::OPT_RIGHT,Modifiers::OPT_RIGHT,true),n));
        assert!(!tap.feed_observed(key(Key::A,Modifiers::OPT_RIGHT,false),handy_keys::KeyOrigin::Reconciled,n));
        assert!(!tap.feed(modifier(Modifiers::empty(),Modifiers::OPT_RIGHT,false),n));
    }
    #[test] fn tap_requires_full_independent_release() {
        let mut t = tap(); let now = Instant::now();
        assert!(!t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::OPT_RIGHT, true), now));
        assert!(t.feed(modifier(Modifiers::empty(), Modifiers::OPT_RIGHT, false), now));
        assert!(!t.feed(modifier(Modifiers::empty(), Modifiers::OPT_RIGHT, false), now));
    }
    #[test]
    fn configured_standalone_alt_and_win_taps_disarm_native_menu_only_on_release() {
        use handy_keys::{KeyOrigin, StandaloneTapMaskControl, StandaloneTapMenuMask};
        let now=Instant::now();
        for (shortcut,side) in [("alt_right",Modifiers::OPT_RIGHT),("alt_left",Modifiers::OPT_LEFT),
                                ("winleft",Modifiers::CMD_LEFT),("winright",Modifiers::CMD_RIGHT)] {
            let control=StandaloneTapMaskControl::default();
            control.configure(Some(shortcut.parse().unwrap()),Duration::from_secs(1));
            let mut native=StandaloneTapMenuMask::new(control);
            assert!(!native.feed(modifier(side,side,true),KeyOrigin::Physical,now,false));
            assert!(native.feed(modifier(Modifiers::empty(),side,false),KeyOrigin::Physical,
                now+Duration::from_millis(100),false),"configured {shortcut} tap must disarm the native menu before its release is forwarded");
            assert!(!native.feed(modifier(Modifiers::empty(),side,false),KeyOrigin::Physical,now,false));
        }
    }
    fn native_tap_mask() -> (handy_keys::StandaloneTapMaskControl,handy_keys::StandaloneTapMenuMask) {
        let control=handy_keys::StandaloneTapMaskControl::default();
        control.configure(Some("alt_right".parse().unwrap()),Duration::from_secs(1));
        let mask=handy_keys::StandaloneTapMenuMask::new(control.clone());(control,mask)
    }
    #[test]
    fn standalone_menu_mask_preserves_altgr_keyboard_and_mouse_chords() {
        use handy_keys::KeyOrigin::Physical;
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;
        for other in [Key::Q,Key::A,Key::MouseLeft,Key::MouseX1] {
            let (_,mut mask)=native_tap_mask();
            assert!(!mask.feed(modifier(side,side,true),Physical,n,false));
            assert!(!mask.feed(key(other,side,true),Physical,n,false));
            assert!(!mask.feed(key(other,side,false),Physical,n,false));
            assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n,false));
        }
        let (_,mut mask)=native_tap_mask();
        mask.feed(modifier(side,side,true),Physical,n,false);
        mask.feed(modifier(side|Modifiers::CTRL_LEFT,Modifiers::CTRL_LEFT,true),Physical,n,false);
        mask.feed(modifier(side,Modifiers::CTRL_LEFT,false),Physical,n,false);
        assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n,false));
    }
    #[test]
    fn standalone_menu_mask_preserves_win_chords_and_unconfigured_menu_keys() {
        use handy_keys::{KeyOrigin::Physical,StandaloneTapMaskControl,StandaloneTapMenuMask};
        let n=Instant::now();let control=StandaloneTapMaskControl::default();
        control.configure(Some("winleft".parse().unwrap()),Duration::from_secs(1));
        let mut mask=StandaloneTapMenuMask::new(control);
        mask.feed(modifier(Modifiers::CMD_LEFT,Modifiers::CMD_LEFT,true),Physical,n,false);
        mask.feed(key(Key::A,Modifiers::CMD_LEFT,true),Physical,n,false);
        mask.feed(key(Key::A,Modifiers::CMD_LEFT,false),Physical,n,false);
        assert!(!mask.feed(modifier(Modifiers::empty(),Modifiers::CMD_LEFT,false),Physical,n,false));
        for wrong in [Modifiers::CMD_RIGHT,Modifiers::OPT_RIGHT,Modifiers::OPT_LEFT] {
            assert!(!mask.feed(modifier(wrong,wrong,true),Physical,n,false));
            assert!(!mask.feed(modifier(Modifiers::empty(),wrong,false),Physical,n,false));
        }
    }
    #[test]
    fn standalone_menu_mask_preserves_long_hold_and_does_not_refresh_on_repeat() {
        use handy_keys::KeyOrigin::Physical;
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;let(_,mut mask)=native_tap_mask();
        mask.feed(modifier(side,side,true),Physical,n,false);
        mask.feed(modifier(side,side,true),Physical,n+Duration::from_millis(900),false);
        assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n+Duration::from_millis(1001),false));
        mask.feed(modifier(side,side,true),Physical,n,false);
        assert!(mask.feed(modifier(Modifiers::empty(),side,false),Physical,n+Duration::from_secs(1),false));
        mask.feed(modifier(side,side,true),Physical,n,false);
        assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n+Duration::from_micros(1_000_001),false));
    }
    #[test]
    fn standalone_menu_mask_requires_no_other_held_key_at_both_edges() {
        use handy_keys::KeyOrigin::Physical;
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;
        for (at_down,at_up) in [(true,false),(false,true),(true,true)] {
            let (_,mut mask)=native_tap_mask();
            mask.feed(modifier(side,side,true),Physical,n,at_down);
            assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n,at_up));
        }
    }
    #[test]
    fn standalone_menu_mask_disable_capture_and_policy_replacement_cancel_old_hold() {
        use handy_keys::KeyOrigin::Physical;
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;
        for replacement in [None,Some("ctrl+k"),Some("alt_left"),Some("alt_right")] {
            let(control,mut mask)=native_tap_mask();
            mask.feed(modifier(side,side,true),Physical,n,false);
            control.configure(replacement.map(|value|value.parse().unwrap()),Duration::from_secs(1));
            assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n,false));
        }
    }
    #[test]
    fn standalone_menu_mask_reconciled_release_reset_and_lifecycle_cannot_finish_old_tap() {
        use handy_keys::KeyOrigin::{Physical,Reconciled};
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;
        for lifecycle in 0..3 {
            let (_,mut mask)=native_tap_mask();
            mask.feed(modifier(side,side,true),Physical,n,false);
            match lifecycle {0=>mask.reset(),1=>mask.disable(),_=>{
                assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Reconciled,n,false));}}
            assert!(!mask.feed(modifier(Modifiers::empty(),side,false),Physical,n,false));
        }
    }
    #[test]
    fn standalone_menu_replacement_batch_keeps_mask_before_correct_side_release() {
        use handy_keys::{standalone_menu_release_batch,STANDALONE_MENU_MASK_VK,STANDALONE_MENU_MASK_EXTRA_INFO};
        for (vk,extended) in [(0xa4,false),(0xa5,true),(0x5b,true),(0x5c,true)] {
            let batch=standalone_menu_release_batch(vk).unwrap();
            assert_eq!(batch[0].virtual_key,STANDALONE_MENU_MASK_VK);assert!(!batch[0].key_up);assert!(!batch[0].extended);
            assert_eq!(batch[1].virtual_key,STANDALONE_MENU_MASK_VK);assert!(batch[1].key_up);assert!(!batch[1].extended);
            assert_eq!(batch[2].virtual_key,vk);assert!(batch[2].key_up);assert_eq!(batch[2].extended,extended);
            assert!(batch.iter().all(|event|event.extra_info==STANDALONE_MENU_MASK_EXTRA_INFO));
        }
        assert!(standalone_menu_release_batch(0x12).is_none());
        assert!(standalone_menu_release_batch(0x41).is_none());
    }
    #[test]
    fn standalone_menu_replacement_failure_never_swallows_physical_release() {
        use handy_keys::{standalone_release_disposition,StandaloneReleaseDisposition::*};
        for count in [0,1,2,4,u32::MAX] {assert_eq!(standalone_release_disposition(count),PreservePhysicalRelease);}
        assert_eq!(standalone_release_disposition(3),ReplacePhysicalRelease);
    }
    #[test]
    fn injected_menu_mask_release_and_paste_chords_never_enter_gesture_policy() {
        use handy_keys::{observed_keyboard_event_is_physical,KeyOrigin::Physical,STANDALONE_MENU_MASK_EXTRA_INFO};
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;let(_,mut mask)=native_tap_mask();
        for (vk,flags,marker) in [(0xe8,0x10,STANDALONE_MENU_MASK_EXTRA_INFO),
            (0xa5,0x10,STANDALONE_MENU_MASK_EXTRA_INFO),(0x11,0x10,0x534d_5041),(0x56,0x10,0x534d_5041)] {
            assert!(!observed_keyboard_event_is_physical(vk,flags,marker));
        }
        assert!(!observed_keyboard_event_is_physical(0xe8,0,STANDALONE_MENU_MASK_EXTRA_INFO));
        assert!(observed_keyboard_event_is_physical(0xa5,0x01,0));
        assert!(observed_keyboard_event_is_physical(0x41,0,0));
        // Filtered synthetic releases do not complete a physical hold.
        mask.feed(modifier(side,side,true),Physical,n,false);
        if observed_keyboard_event_is_physical(0xa5,0x10,STANDALONE_MENU_MASK_EXTRA_INFO) {
            panic!("synthetic release must be excluded before feed");
        }
        assert!(mask.feed(modifier(Modifiers::empty(),side,false),Physical,n,false));
    }
    #[test]
    fn standalone_menu_mask_detects_modifier_held_before_hook_without_rejecting_altgr_phantom() {
        use handy_keys::standalone_tap_has_other_modifier;
        let right=Modifiers::OPT_RIGHT;
        assert!(standalone_tap_has_other_modifier(right,right|Modifiers::CTRL_RIGHT,false));
        assert!(standalone_tap_has_other_modifier(right,right|Modifiers::OPT_LEFT,false));
        assert!(standalone_tap_has_other_modifier(right,right|Modifiers::CTRL_LEFT,false));
        assert!(!standalone_tap_has_other_modifier(right,right|Modifiers::CTRL_LEFT,true));
        assert!(!standalone_tap_has_other_modifier(right,right,true));
        assert!(standalone_tap_has_other_modifier(right,right|Modifiers::CTRL_RIGHT,true));
    }
    #[test]
    fn unmapped_physical_key_cancels_native_mask_and_recording_tap() {
        use handy_keys::KeyOrigin::Physical;
        let n=Instant::now();let side=Modifiers::OPT_RIGHT;let(_,mut mask)=native_tap_mask();let mut gesture=tap();
        let down=modifier(side,side,true);
        assert!(!gesture.feed(down,n));assert!(!mask.feed(down,Physical,n,false));
        let unknown=KeyEvent{modifiers:side,key:None,is_key_down:true,changed_modifier:None};
        assert!(!gesture.feed(unknown,n));assert!(!mask.feed(unknown,Physical,n,false));
        let up=modifier(Modifiers::empty(),side,false);
        assert!(!gesture.feed(up,n));assert!(!mask.feed(up,Physical,n,false));
    }
    #[test] fn altgr_chord_never_toggles() {
        let mut t = tap(); let n = Instant::now();
        t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::OPT_RIGHT, true), n);
        t.feed(key(Key::Q, Modifiers::OPT_RIGHT, true), n);
        t.feed(key(Key::Q, Modifiers::OPT_RIGHT, false), n);
        assert!(!t.feed(modifier(Modifiers::empty(), Modifiers::OPT_RIGHT, false), n));
    }
    #[test] fn reset_cancels_synthetic_or_late_release() {
        let mut t = tap(); let n = Instant::now();
        t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::OPT_RIGHT, true), n); t.reset();
        assert!(!t.feed(modifier(Modifiers::empty(), Modifiers::OPT_RIGHT, false), n));
    }
    #[test] fn side_and_extra_modifiers_are_preserved() {
        let mut t = tap(); let n = Instant::now();
        assert!(!t.feed(modifier(Modifiers::OPT_LEFT, Modifiers::OPT_LEFT, true), n));
        assert!(!t.feed(modifier(Modifiers::empty(), Modifiers::OPT_LEFT, false), n));
        t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::OPT_RIGHT, true), n);
        t.feed(modifier(Modifiers::OPT_RIGHT | Modifiers::CTRL_LEFT, Modifiers::CTRL_LEFT, true), n);
        t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::CTRL_LEFT, false), n);
        assert!(!t.feed(modifier(Modifiers::empty(), Modifiers::OPT_RIGHT, false), n));
    }
    #[test] fn repeat_cannot_extend_hold() {
        let mut t = tap(); let n = Instant::now();
        t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::OPT_RIGHT, true), n);
        t.feed(modifier(Modifiers::OPT_RIGHT, Modifiers::OPT_RIGHT, true), n + Duration::from_millis(900));
        assert!(!t.feed(modifier(Modifiers::empty(), Modifiers::OPT_RIGHT, false), n + Duration::from_millis(1200)));
    }
    #[test] fn configurable_chord_toggles_once_on_down_not_repeat_or_release() {
        let mut t = ShortcutTap::new("ctrl+k".parse().unwrap(), Duration::from_secs(1)); let n = Instant::now();
        t.feed(modifier(Modifiers::CTRL_LEFT, Modifiers::CTRL_LEFT, true), n);
        assert!(t.feed(key(Key::K, Modifiers::CTRL_LEFT, true), n));
        assert!(!t.feed(key(Key::K, Modifiers::CTRL_LEFT, true), n));
        assert!(!t.feed(key(Key::K, Modifiers::CTRL_LEFT, false), n));
        assert!(!t.feed(key(Key::K, Modifiers::CTRL_LEFT, false), n));
    }
    #[test] fn timed_out_preference_update_cannot_apply_later() {
        let (tx, _rx) = bounded(1);
        let state = Arc::new(Mutex::new(UpdateState::Cancelled));
        let ack = UpdateAck { signal: tx, state };
        let mut applied = false; ack.apply(|| { applied = true; Ok(()) });
        assert!(!applied);
    }
    // These runners own real threads/resources but never install native hooks.
    struct ReleaseProbe(Arc<AtomicBool>);
    impl Drop for ReleaseProbe {
        fn drop(&mut self) { self.0.store(true, Ordering::SeqCst); }
    }
    fn assert_retryable_owner(mut owner: HotkeyService, release: Sender<()>, released: Arc<AtomicBool>) {
        assert!(!owner.owner_released());
        assert!(!released.load(Ordering::SeqCst));
        assert!(matches!(owner.shutdown(Duration::ZERO), Err(PlatformError::Timeout("hook shutdown"))));
        assert!(owner.worker.is_some(), "timeout must not detach the actual owner");
        assert!(matches!(owner.set_capture(true), Err(PlatformError::Disconnected)));
        assert!(matches!(owner.resume(), Err(PlatformError::Disconnected)));
        assert!(matches!(owner.reset(), Err(PlatformError::Disconnected)));
        release.send(()).unwrap();
        owner.shutdown(Duration::from_secs(2)).unwrap();
        assert!(released.load(Ordering::SeqCst), "ACK follows resource destruction");
        assert!(owner.owner_released());
        assert!(owner.worker.is_none(), "successful shutdown actually joined");
        owner.shutdown(Duration::ZERO).unwrap();
    }
    #[test]
    fn readiness_timeout_preserves_owner_until_actual_cleanup() {
        let (release, wait) = bounded(1);
        let released = Arc::new(AtomicBool::new(false));
        let probe = ReleaseProbe(Arc::clone(&released));
        let failure = HotkeyService::start_worker(Duration::ZERO, move |_, stopping, ready| {
            let _probe = probe;
            wait.recv().unwrap();
            assert!(stopping.load(Ordering::SeqCst));
            // A late constructor response cannot turn a returned failure into ready.
            let _ = ready.send(Ok(()));
        }).unwrap_err();
        let (error, owner) = failure.into_parts();
        assert!(matches!(error, PlatformError::Timeout("hook readiness")));
        assert_retryable_owner(owner.unwrap(), release, released);
    }
    #[test]
    fn nested_startup_cleanup_join_keeps_outer_owner_until_inner_exit() {
        let (release, wait) = bounded(1);
        let released = Arc::new(AtomicBool::new(false));
        let probe = ReleaseProbe(Arc::clone(&released));
        let failure = HotkeyService::start_worker(Duration::ZERO, move |_, _, ready| {
            // Mirrors the vendored timeout cleanup: outer constructor cannot
            // return until its actual inner resource-owner thread has joined.
            let inner = thread::spawn(move || {
                let _probe = probe;
                wait.recv().unwrap();
            });
            inner.join().unwrap();
            let _ = ready.send(Err("nested constructor readiness timeout".into()));
        }).unwrap_err();
        assert!(matches!(failure.error, PlatformError::Timeout("hook readiness")));
        assert_retryable_owner(failure.owner.unwrap(), release, released);
    }
    #[test]
    fn readiness_error_preserves_owner_while_cleanup_is_pending() {
        let (release, wait) = bounded(1);
        let released = Arc::new(AtomicBool::new(false));
        let probe = ReleaseProbe(Arc::clone(&released));
        let failure = HotkeyService::start_worker(Duration::from_secs(2), move |_, _, ready| {
            let _probe = probe;
            ready.send(Err("watcher initialization failed".into())).unwrap();
            wait.recv().unwrap();
        }).unwrap_err();
        assert!(matches!(failure.error, PlatformError::Unavailable(_)));
        assert_retryable_owner(failure.owner.unwrap(), release, released);
    }
    #[test]
    fn readiness_disconnect_preserves_owner_while_cleanup_is_pending() {
        let (release, wait) = bounded(1);
        let released = Arc::new(AtomicBool::new(false));
        let probe = ReleaseProbe(Arc::clone(&released));
        let failure = HotkeyService::start_worker(Duration::from_secs(2), move |_, _, ready| {
            let _probe = probe;
            drop(ready);
            wait.recv().unwrap();
        }).unwrap_err();
        assert!(matches!(failure.error, PlatformError::Disconnected));
        assert_retryable_owner(failure.owner.unwrap(), release, released);
    }
    #[test]
    fn ready_owner_shutdown_timeout_is_retryable_and_ack_is_after_drop() {
        let (release, wait) = bounded(1);
        let released = Arc::new(AtomicBool::new(false));
        let probe = ReleaseProbe(Arc::clone(&released));
        let owner = HotkeyService::start_worker(Duration::from_secs(2), move |_, _, ready| {
            let _probe = probe;
            ready.send(Ok(())).unwrap();
            wait.recv().unwrap();
        }).unwrap();
        assert!(owner.ready);
        assert_retryable_owner(owner, release, released);
    }
    #[test]
    fn owner_panic_is_reported_once_after_join_then_release_is_idempotent() {
        let (release, wait) = bounded(1);
        let released = Arc::new(AtomicBool::new(false));
        let probe = ReleaseProbe(Arc::clone(&released));
        let mut owner = HotkeyService::start_worker(Duration::from_secs(2), move |_, _, ready| {
            let _probe = probe;
            ready.send(Ok(())).unwrap();
            wait.recv().unwrap();
            panic!("isolated owner failure");
        }).unwrap();
        release.send(()).unwrap();
        assert!(matches!(owner.shutdown(Duration::from_secs(2)), Err(PlatformError::Unavailable(_))));
        assert!(released.load(Ordering::SeqCst));
        assert!(owner.worker.is_none());
        assert!(owner.owner_released());
        owner.shutdown(Duration::ZERO).unwrap();
    }
    #[test]
    fn invalid_shortcut_has_no_spawned_owner() {
        let failure = HotkeyService::start("not-a-valid-shortcut", Duration::from_secs(1), |_| {}).unwrap_err();
        assert!(matches!(failure.error, PlatformError::Invalid(_)));
        assert!(failure.owner.is_none());
    }

}

#[cfg(target_os = "macos")]
#[path = "macos/hotkeys.rs"]
mod macos_hotkeys;
#[cfg(target_os = "macos")]
use macos_hotkeys::run;
