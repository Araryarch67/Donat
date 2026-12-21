// Donat's WhatsApp helper (from wa-scraper): commands as JSON lines on stdin, events as JSON lines on stdout.
// Args: <auth dir> <output dir>. Profile photos are plain JPEGs from pps.whatsapp.net; statuses are decrypted media.
const fs = require('fs');
const path = require('path');
const readline = require('readline');
const { Client, LocalAuth } = require('whatsapp-web.js');
const QRCode = require('qrcode-terminal/vendor/QRCode');
const QRLevel = require('qrcode-terminal/vendor/QRCode/QRErrorCorrectLevel');

const [authDir, outDir] = process.argv.slice(2);
const emit = (o) => process.stdout.write(JSON.stringify(o) + '\n');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const isJpeg = (b) => b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff;
const safe = (s) => String(s).replace(/[\\/:*?"<>|\x00-\x1f]/g, '_').trim().slice(0, 80) || 'unknown';
const toNumber = (s) => s.replace(/\D/g, '').replace(/^0/, '62'); // shortcut: leading 0 assumed Indonesian (+62), pass +CC for other countries
const extOf = (filename, mimetype) => {
  const ext = (path.extname(filename || '').slice(1) || (mimetype || '').split(';')[0].split('/')[1] || 'bin').toLowerCase();
  return /^[a-z0-9]{1,8}$/.test(ext) ? ext : 'bin';
};
const stamp = (t) => {
  const d = new Date(t * 1000), p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}_${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
};
console.assert(toNumber('0812-3456-7890') === '6281234567890' && extOf(null, 'video/mp4') === 'mp4' && safe('a/b') === 'a_b', 'helper self-check');

const browsers = [
  process.env.CHROME_PATH,
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
  process.env.LOCALAPPDATA && path.join(process.env.LOCALAPPDATA, 'Google\\Chrome\\Application\\chrome.exe'),
  'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
  'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
].filter(Boolean);
const exe = browsers.find((p) => fs.existsSync(p));
if (!exe) {
  emit({ t: 'error', msg: 'WhatsApp needs Google Chrome or Microsoft Edge installed.' });
  process.exit(1);
}

const client = new Client({ authStrategy: new LocalAuth({ dataPath: authDir }), puppeteer: { executablePath: exe, headless: true } });
client.on('qr', (qr) => {
  const q = new QRCode(-1, QRLevel.L);
  q.addData(qr);
  q.make();
  emit({ t: 'qr', m: q.modules.map((row) => row.map((b) => (b ? '1' : '0')).join('')) });
});
client.on('loading_screen', (p) => emit({ t: 'status', msg: `Loading WhatsApp ${p}%` }));
client.on('authenticated', () => emit({ t: 'status', msg: 'Logged in, loading chats…' }));
client.on('auth_failure', (m) => emit({ t: 'error', msg: `Login failed: ${m}` }));
client.on('disconnected', (r) => {
  emit({ t: 'logout', msg: String(r) });
  process.exit(0);
});
client.on('ready', () => emit({ t: 'ready', me: client.info?.pushname || client.info?.wid?.user || '' }));

const nameOf = async (id) => {
  const c = await client.getContactById(id).catch(() => null);
  return (c && (c.name || c.pushname || c.number)) || id.split('@')[0];
};

// Numbers (8+ digits) are looked up directly; words match saved contact names.
async function profilePhotos(query) {
  const dir = path.join(outDir, 'Profile photos');
  fs.mkdirSync(dir, { recursive: true });
  const targets = [];
  for (const part of query.split(/[,\n]/).map((s) => s.trim()).filter(Boolean)) {
    if (/^[\d+\-\s().]+$/.test(part) && toNumber(part).length >= 8) {
      const wid = await client.getNumberId(toNumber(part));
      if (!wid) emit({ t: 'note', msg: `${part}: not on WhatsApp` });
      else targets.push({ id: wid._serialized, label: toNumber(part), file: toNumber(part) });
    } else {
      const q = part.toLowerCase();
      const hits = (await client.getContacts()).filter((c) => c.isMyContact && !c.isGroup && c.name && c.name.toLowerCase().includes(q));
      if (!hits.length) emit({ t: 'note', msg: `"${part}": no saved contact with that name` });
      for (const c of hits) targets.push({ id: c.id._serialized, label: c.name, file: `${safe(c.name)}_${c.number || c.id.user}` });
    }
  }
  let saved = 0;
  for (const t of targets) {
    try {
      const url = await client.getProfilePicUrl(t.id);
      if (!url) {
        emit({ t: 'note', msg: `${t.label}: no photo, or it is hidden from you` });
        continue;
      }
      const res = await fetch(url);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const buf = Buffer.from(await res.arrayBuffer());
      if (!isJpeg(buf)) throw new Error('not a JPEG');
      const file = path.join(dir, `${t.file}.jpg`);
      fs.writeFileSync(file, buf);
      emit({ t: 'saved', path: file, label: t.label });
      saved++;
    } catch (e) {
      emit({ t: 'note', msg: `${t.label}: ${e.message}` });
    }
    await sleep(400); // shortcut: fixed delay against rate limits, raise it if WhatsApp throttles
  }
  emit({ t: 'done', msg: `${saved} of ${targets.length} profile photos saved` });
}

async function storyList() {
  const list = (await client.getBroadcasts()).filter((b) => b.msgs?.length);
  const out = [];
  for (const b of list) {
    out.push({ id: b.id._serialized, name: await nameOf(b.id._serialized), count: b.msgs.filter((m) => m.hasMedia).length, total: b.msgs.length, last: b.timestamp || 0 });
  }
  out.sort((a, b) => b.last - a.last);
  emit({ t: 'stories', list: out });
}

// ids: contact ids, or empty for everyone. Re-runs skip files already on disk.
async function storyDownload(ids) {
  const all = (await client.getBroadcasts()).filter((b) => b.msgs?.length && (!ids.length || ids.includes(b.id._serialized)));
  let ok = 0, skipped = 0, failed = 0;
  for (const b of all) {
    const dir = path.join(outDir, 'Status', safe(await nameOf(b.id._serialized)));
    fs.mkdirSync(dir, { recursive: true });
    const done = new Set(fs.readdirSync(dir).map((f) => path.parse(f).name));
    for (const m of b.msgs.filter((m) => m.hasMedia)) {
      const base = `${stamp(m.timestamp)}_${m.id.id}`;
      if (done.has(base)) {
        skipped++;
        continue;
      }
      try {
        const media = await m.downloadMedia();
        if (!media) throw new Error('expired');
        const file = path.join(dir, `${base}.${extOf(media.filename, media.mimetype)}`);
        fs.writeFileSync(file, Buffer.from(media.data, 'base64'));
        emit({ t: 'saved', path: file, label: m.body || path.basename(file) });
        ok++;
      } catch (e) {
        failed++;
        emit({ t: 'note', msg: `${base}: ${e.message}` });
      }
      await sleep(300); // shortcut: fixed delay, raise it if WhatsApp throttles
    }
  }
  emit({ t: 'done', msg: `Status: ${ok} saved, ${skipped} already saved, ${failed} failed` });
}

// One command at a time, in order, and none before WhatsApp is ready.
let queue = new Promise((resolve) => client.once('ready', resolve));
readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let cmd;
  try {
    cmd = JSON.parse(line);
  } catch {
    return;
  }
  queue = queue.then(async () => {
    try {
      if (cmd.c === 'pfp') await profilePhotos(cmd.q || '');
      else if (cmd.c === 'stories') await storyList();
      else if (cmd.c === 'story_dl') await storyDownload(cmd.ids || []);
      else if (cmd.c === 'logout') await client.logout();
    } catch (e) {
      emit({ t: 'error', msg: e.message });
    }
  });
});
process.stdin.on('end', () => client.destroy().finally(() => process.exit(0)));

client.initialize().catch((e) => {
  emit({ t: 'error', msg: e.message });
  process.exit(1);
});
