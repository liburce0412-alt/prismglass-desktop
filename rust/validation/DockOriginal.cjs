const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');

const input = readFileSync(0, 'utf8').trim();
if (!input) process.exit(0);
const cases = readFileSync(resolve(__dirname, '../desktop/tests/dock-cases.tsv'), 'utf8').trim().split(/\r?\n/);
if (!cases.includes(input)) throw Error('No matching production Lua capture for this input');
const capture = readFileSync(process.env.PRISMGLASS_DOCK_REFERENCE, 'utf8').trim().split(/\r?\n/);
if (capture.pop() !== 'DONE') throw Error('Incomplete native Rainmeter run');
const prefix = input.split('\t')[0] + '\t';
const rows = capture.filter(row => row.startsWith(prefix));
if (rows.length !== input.split('\t')[8].length) throw Error('Missing native Dock slots');
process.stdout.write(rows.join('\n') + '\n');
