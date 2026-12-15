import React from 'react';
import ReactDOM from 'react-dom/client';
import { Theme } from '@radix-ui/themes';
// Only the palettes used by Theme and component color props are needed.
// Page layouts use local CSS. The few built-in layout props we use are in styles.css.
import '@radix-ui/themes/tokens/colors/gray.css';
import '@radix-ui/themes/tokens/colors/slate.css';
import '@radix-ui/themes/tokens/colors/blue.css';
import '@radix-ui/themes/tokens/colors/red.css';
import '@radix-ui/themes/tokens/base.css';
import '@radix-ui/themes/components.css';
import { DesktopProvider } from './services/DesktopProvider';
import { ModeProvider } from './hooks/useModes';
import './styles.css';
import './lucian.css';
import './scrollbars.css';

// Start the native subscription while loading only this window's UI.
const recorder = new URLSearchParams(location.search).get('window') === 'recorder';
// Keep the transparent window clear while its lazy surface is still loading.
if (recorder) document.documentElement.dataset.surface = 'recorder';
const Surface = recorder
  ? React.lazy(() => import('./windows/RecorderWindow').then(m => ({ default: m.RecorderWindow })))
  : React.lazy(() => import('./App').then(m => ({ default: m.App })));

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <Theme appearance="light" accentColor="blue" grayColor="slate" radius="large" scaling="100%">
      <DesktopProvider>
        <ModeProvider>
          <React.Suspense fallback={null}>
            <Surface />
          </React.Suspense>
        </ModeProvider>
      </DesktopProvider>
    </Theme>
  </React.StrictMode>,
);
