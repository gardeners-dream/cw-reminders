'use strict';
const { contextBridge, ipcRenderer } = require('electron');
const CH = ['state', 'nudge', 'mode', 'focus-new'];
contextBridge.exposeInMainWorld('api', {
  state: () => ipcRenderer.invoke('state'),
  getMode: () => ipcRenderer.invoke('mode'),
  act: op => ipcRenderer.invoke('act', op),
  setMode: m => ipcRenderer.send('mode', m),
  hide: () => ipcRenderer.send('hide'),
  on: (ch, fn) => { if (CH.includes(ch)) ipcRenderer.on(ch, (e, d) => fn(d)); }
});
