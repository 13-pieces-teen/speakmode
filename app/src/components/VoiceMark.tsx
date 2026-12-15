/** SpeakMode's quiet voice mark; decorative wherever the product name is visible. */
export function VoiceMark() {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden="true">
    <path d="M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4" />
  </svg>;
}

export function MicrophoneIcon() {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true">
    <rect x="8.4" y="2" width="7.2" height="13" rx="3.6" />
    <path d="M5 11.5a7 7 0 0 0 14 0M12 18.5V22M9 22h6" />
  </svg>;
}
