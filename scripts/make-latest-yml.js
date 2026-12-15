#!/usr/bin/env node
// Writes latest.yml next to an installer: the update manifest read both by this
// app's updater (src-tauri/src/update.rs) and by the 1.x versions (electron-updater).
//   node scripts/make-latest-yml.js <installer.exe> <version>
'use strict';
const fs = require('fs'), path = require('path'), crypto = require('crypto');
const [file, version] = process.argv.slice(2);
if (!file || !/^\d+\.\d+\.\d+$/.test(version || '')) { console.error('usage: make-latest-yml.js <installer.exe> <x.y.z>'); process.exit(1); }
const data = fs.readFileSync(file), name = path.basename(file);
if (!/^[A-Za-z0-9._-]+\.exe$/.test(name)) { console.error(`"${name}": the installer's name may only contain letters, digits, dots, dashes and underscores`); process.exit(1); }
const sha512 = crypto.createHash('sha512').update(data).digest('base64');
const yml = `version: ${version}
files:
  - url: ${name}
    sha512: ${sha512}
    size: ${data.length}
path: ${name}
sha512: ${sha512}
releaseDate: '${new Date().toISOString()}'
`;
fs.writeFileSync(path.join(path.dirname(file), 'latest.yml'), yml);
process.stdout.write(yml);
