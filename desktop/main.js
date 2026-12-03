import { app, BrowserWindow, dialog, session } from 'electron';
import { randomBytes } from 'node:crypto';
import path from 'node:path';

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  let window;
  app.on('second-instance', () => {
    if (window?.isMinimized()) window.restore();
    window?.focus();
  });
  app.on('window-all-closed', () => app.quit());

  app.whenReady().then(async () => {
    const data = app.getPath('userData');
    const token = randomBytes(32).toString('hex');
    process.env.AUTOCUT_DESKTOP_TOKEN = token;
    process.env.AUTOCUT_DATA_DIR = data;
    process.env.AUTOCUT_STATE_DIR = path.join(data, 'state');
    if (app.isPackaged) {
      process.env.AUTOCUT_FFMPEG = path.join(process.resourcesPath, 'ffmpeg', 'ffmpeg.exe');
      process.env.AUTOCUT_FFPROBE = path.join(process.resourcesPath, 'ffmpeg', 'ffprobe.exe');
    }

    const { startServer } = await import('../server/index.js');
    const server = await startServer(0);
    const origin = `http://127.0.0.1:${server.address().port}`;
    const desktopSession = session.fromPartition('autocut-desktop');
    desktopSession.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
    desktopSession.webRequest.onBeforeSendHeaders((details, callback) => {
      if (new URL(details.url).origin !== origin) return callback({ cancel: true });
      details.requestHeaders['X-AutoCut-Desktop'] = token;
      callback({ requestHeaders: details.requestHeaders });
    });
    desktopSession.on('will-download', (_event, item) => {
      item.setSaveDialogOptions({
        title: 'Save MP4 export',
        defaultPath: path.join(app.getPath('downloads'), path.basename(item.getFilename())),
        filters: [{ name: 'MP4 video', extensions: ['mp4'] }],
      });
    });

    const smoke = process.argv.includes('--smoke-test');
    window = new BrowserWindow({
      title: 'AutoCut Studio',
      show: !smoke,
      width: 1440,
      height: 920,
      autoHideMenuBar: true,
      webPreferences: {
        session: desktopSession,
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
      },
    });
    window.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
    window.webContents.on('will-navigate', (event) => event.preventDefault());
    app.on('before-quit', () => server.close());
    await window.loadURL(origin);
    if (smoke) {
      const ready = await window.webContents.executeJavaScript(`(async () => {
        for (let i = 0; i < 50; i++) {
          if (document.querySelector('#ffmpegBadge')?.classList.contains('badge-ok')) break;
          await new Promise(resolve => setTimeout(resolve, 200));
        }
        return fetch('/api/health').then(response => response.json()).then(health =>
          health.ok && health.ffmpeg && health.ffprobe &&
          health.ffmpegVersion !== 'unknown' &&
          document.documentElement.lang === 'en' &&
          document.querySelector('#ffmpegBadge')?.classList.contains('badge-ok') &&
          document.querySelector('#fileInput')?.accept.includes('.mts') &&
          document.querySelector('#btnAutoEdit')?.textContent.includes('Auto Edit'))
      })()`);
      app.exit(ready ? 0 : 1);
    }
  }).catch((error) => {
    if (!process.argv.includes('--smoke-test')) {
      dialog.showErrorBox('AutoCut Studio could not start', error.message);
    }
    app.exit(1);
  });
}
