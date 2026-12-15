'use strict';
const { contextBridge, ipcRenderer } = require('electron');
const CH = ['state', 'nudge', 'mode', 'focus-new', 'update', 'open-settings'];
contextBridge.exposeInMainWorld('api', {
  state: () => ipcRenderer.invoke('state'),
  getMode: () => ipcRenderer.invoke('mode'),
  act: op => ipcRenderer.invoke('act', op),
  setMode: m => ipcRenderer.send('mode', m),
  hide: () => ipcRenderer.send('hide'),
  nextNudge: () => ipcRenderer.invoke('next-nudge'),
  autostart: () => ipcRenderer.invoke('autostart'),
  updateState: () => ipcRenderer.invoke('update-state'),
  checkUpdates: () => ipcRenderer.send('update-check'),
  downloadUpdate: () => ipcRenderer.send('update-download'),
  installUpdate: () => ipcRenderer.send('update-install'),
  on: (ch, fn) => { if (CH.includes(ch)) ipcRenderer.on(ch, (e, d) => fn(d)); }
});
