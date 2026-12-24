import { createRoot } from 'react-dom/client';
import { App } from './App';
import { Quick } from './components/Quick';
import '@fontsource-variable/inter/wght.css';
import '@fontsource/pixelify-sans/600.css';
import './styles/tokens.css';
import './styles/base.css';
import './styles/shell.css';
import './styles/chat.css';
import './styles/composer.css';
import './styles/pages.css';

createRoot(document.getElementById('root')!).render(location.hash === '#quick' ? <Quick /> : <App />);
