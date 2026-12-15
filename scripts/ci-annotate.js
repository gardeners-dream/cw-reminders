#!/usr/bin/env node
// Attaches a text file (or, with --base64, any small file) to the commit as GitHub
// "notice" annotations, split into pieces because one annotation holds about 4,000 characters.
//   node scripts/ci-annotate.js <title> <file> [--base64] [--error-if=<regex>]
'use strict';
const fs = require('fs');
const [title, file, ...flags] = process.argv.slice(2);
if (!file || !fs.existsSync(file)) process.exit(0);
const b64 = flags.includes('--base64');
const errorIf = (flags.find(f => f.startsWith('--error-if=')) || '').slice(11);
const text = b64 ? fs.readFileSync(file).toString('base64') : fs.readFileSync(file, 'utf8').replace(/\r/g, '');
const MAX = 3000, parts = [];
if (b64) for (let i = 0; i < text.length; i += MAX) parts.push(text.slice(i, i + MAX));
else {
  let cur = '';
  for (const line of text.split('\n')) {
    if (cur && cur.length + line.length + 1 > MAX) { parts.push(cur); cur = ''; }
    cur += (cur ? '\n' : '') + line.slice(0, MAX);
  }
  if (cur.trim()) parts.push(cur);
}
const esc = s => s.replace(/%/g, '%25').replace(/\n/g, '%0A');
parts.slice(0, 10).forEach((p, i) => {
  const level = errorIf && new RegExp(errorIf, 'm').test(p) ? 'error' : 'notice';
  console.log(`::${level} title=${title} ${i + 1}/${parts.length}::${esc(p)}`);
});
