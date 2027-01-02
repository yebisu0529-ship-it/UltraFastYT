const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.resolve(__dirname, '../..');
const docs = path.resolve(__dirname, '../../docs');
const read = name => fs.readFileSync(path.join(docs, name), 'utf8');
const html = read('index.html');
const app = read('app.js');
const keys = [...html.matchAll(/data-i18n="([^"]+)"/g)].map(match => match[1]);
const issues = 'https://github.com/yebisu0529-ship-it/UltraFastYT/issues';
const downloads = 'https://github.com/yebisu0529-ship-it/UltraFastYT/releases/download/';
const relay = 'https://ultrafastyt-post.studioyebisu.workers.dev/';
const decode = text => text.replaceAll('&gt;', '>').replaceAll('&lt;', '<').replaceAll('&amp;', '&');

test('site uses current fallbacks and local video assets', () => {
  const version = fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8').match(/^version = "([^"]+)"/m)[1];
  const dotted = version.replaceAll('.', ',');
  const forbiddenDashes = /[\u2012-\u2015\u2e3a\u2e3b\ufe58]/;
  const curlyQuotes = /[\u2018\u2019\u201c\u201d]/;
  for (const source of [fs.readFileSync(__filename, 'utf8'), html, app, read('styles.css')]) {
    assert.doesNotMatch(source, forbiddenDashes);
    assert.doesNotMatch(source, curlyQuotes);
  }
  for (const source of [html, app, read('styles.css')]) {
    assert.doesNotMatch(source, /releaseStatusDot|status-dot|led-indicator|galleryAxisDot|stage-axis-dot/);
  }
  for (const file of ['docs/index.html', 'docs/app.js', 'README.md', 'README.ja.md', 'docs/API_CONTRACT.md', 'scripts/package.ps1']) {
    assert.ok(fs.readFileSync(path.join(root, file), 'utf8').includes(version), file);
  }
  assert.ok(fs.readFileSync(path.join(root, 'crates/rytm-app/rytm.manifest'), 'utf8').includes(`version="${version}.0"`));
  const rc = fs.readFileSync(path.join(root, 'crates/rytm-app/ultrafastyt.rc'), 'utf8');
  assert.ok(rc.includes(`FILEVERSION ${dotted},0`) && rc.includes(`"${version}.0"`));
  assert.match(html, /property="og:image" content="https:\/\/yebisu0529-ship-it\.github\.io\/UltraFastYT\/assets\/cover\.png"/);
  assert.match(html, /<video[^>]*aria-labelledby="demoHeading"[^>]*controls\s+playsinline\s+preload="metadata"/);
  for (const name of ['promo.mp4', 'promo-poster.jpg', 'promo-en.vtt']) {
    const file = 'assets/' + name;
    assert.ok(html.includes('"' + file + '"'), file);
    assert.ok(fs.statSync(path.join(docs, file)).size > 0, file);
  }
  assert.match(repo('Cargo.toml'), /^license = "GPL-3\.0-only"$/m);
  assert.match(repo('.gitattributes'), /^LICENSE text eol=lf$/m);
  const licenseBytes = fs.readFileSync(path.join(root, 'LICENSE'));
  assert.equal(licenseBytes.length, 35149);
  assert.equal(
    crypto.createHash('sha256').update(licenseBytes).digest('hex'),
    '3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986',
  );
  for (const file of ['docs/index.html', 'docs/app.js', 'README.md', 'README.ja.md']) {
    const body = repo(file);
    assert.ok(body.includes('GPL-3.0-only'), file);
    assert.doesNotMatch(body, /GPL-3\.0-or-later|MIT License|MIT 公開|MIT source/, file);
  }
  assert.match(html, /<track kind="captions"[^>]*srclang="en"/);
});

test('all HTML translations exist in each dictionary', () => {
  const dictionary = vm.runInNewContext(app.match(/const I18N = (Object\.freeze\(\{[\s\S]*?\n  \}\));/)[1]);
  for (const lang of ['ja', 'en']) {
    for (const key of keys) assert.equal(typeof dictionary[lang][key], 'string', lang + '.' + key);
  }
});

function element(tagName) {
  const listeners = {};
  return {
    tagName,
    dataset: {},
    value: '',
    children: [],
    set textContent(value) {
      this.children = [value];
    },
    get textContent() {
      return this.children.map(child => child.textContent ?? child).join('');
    },
    append(...children) {
      this.children.push(...children);
    },
    addEventListener(type, listener) {
      listeners[type] = listener;
    },
    fire(type, event) {
      return listeners[type]({ currentTarget: this, preventDefault() {}, ...event });
    },
  };
}

function mount(status, data, latest = async () => ({ ok: false, status: 403 }), extra = {}, groups = {}) {
  const copy = Object.fromEntries(keys.map(key => [key, element('span')]));
  for (const [key, node] of Object.entries(copy)) node.dataset.i18n = key;
  const nodes = { ...extra };
  for (const id of ['langToggle', 'promoVideo', 'promoSoundBtn', 'feedbackForm', 'feedbackText',
    'feedbackSetup', 'feedbackSetupGroup', 'feedbackSubmitBtn', 'feedbackStatus', 'platformSelect',
    'primaryDownloadBtn', 'primaryDownloadMeta', 'headerDownloadBtn', 'footerDownloadBtn']) {
    assert.ok(html.includes('id="' + id + '"'), id);
    nodes[id] = copy[id] || element();
  }
  const video = nodes.promoVideo;
  Object.assign(video, {
    muted: true, currentTime: 31, plays: 0, textTracks: [{}],
    async play() { this.plays++; },
  });
  const form = nodes.feedbackForm;
  const text = nodes.feedbackText;
  const setup = nodes.feedbackSetup;
  const kind = [...html.matchAll(/name="kind" value="(\w+)"( checked)?/g)].map(match =>
    Object.assign(element('input'), { value: match[1], defaultChecked: Boolean(match[2]) }));
  const site = element('input');
  form.elements = { kind, text, setup, site };
  form.reset = () => {
    kind.value = kind.find(input => input.defaultChecked).value;
    text.value = setup.value = site.value = '';
  };
  form.reset();
  const document = {
    documentElement: element('html'),
    getElementById: id => nodes[id] || null,
    querySelectorAll: selector => selector === '[data-i18n]' ? Object.values(copy) : groups[selector] ?? [],
    createElement: element,
  };
  const requests = [];
  vm.runInNewContext(app, {
    document, navigator: {}, URLSearchParams, AbortController, AbortSignal,
    window: { location: { search: '' }, setTimeout, clearTimeout },
    async fetch(url, options) {
      if (url.startsWith('https://api.github.com/')) return latest();
      requests.push({ url, ...options });
      if (data instanceof Error) throw data;
      return { status, ok: status >= 200 && status < 300, json: async () => data };
    },
  });
  return {
    ...nodes, document, copy, video, kind, text, setup, requests,
    select(value) {
      kind.value = value;
      kind.find(input => input.value === value).fire('change');
    },
    toggle: () => nodes.langToggle.fire('click'),
    submit: () => form.fire('submit'),
  };
}

function checkLink(status, href, label) {
  const link = status.children.find(child => child.tagName === 'a');
  assert.equal(link.href, href);
  assert.equal(link.textContent, label);
  assert.equal(link.target, '_blank');
  assert.equal(link.rel, 'noopener noreferrer');
}

test('kind, localized hints, video, and disclosure follow the selected language', () => {
  const page = mount();
  const { copy, text, setup, feedbackSetupGroup, video } = page;
  assert.equal(page.kind.value, 'bug');
  assert.equal(feedbackSetupGroup.hidden, false);
  assert.match(text.placeholder, /操作/);
  assert.match(setup.placeholder, /WASAPI排他/);
  assert.match(copy.feedbackPrivacyNote.textContent, /公開/);
  assert.match(copy.promoDisclosure.textContent, /AI制作/);
  assert.equal(page.promoSoundBtn.textContent, '音を出して最初から再生');
  page.select('wish');
  assert.equal(feedbackSetupGroup.hidden, true);
  assert.match(text.placeholder, /便利/);
  page.toggle();
  assert.equal(page.document.documentElement.lang, 'en');
  assert.equal(copy.navFeedback.textContent, 'Feedback');
  assert.equal(copy.feedbackWish.textContent, 'Feature request');
  assert.match(copy.feedbackPrivacyNote.textContent, /posted publicly/);
  assert.match(text.placeholder, /like to do/);
  assert.match(copy.demoTitle.textContent, /67 seconds/);
  assert.match(copy.promoDisclosure.textContent, /fictional/);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(page.promoSoundBtn.textContent, 'Play from start with sound');
  page.promoSoundBtn.fire('click');
  assert.equal(video.muted, false);
  assert.equal(video.currentTime, 0);
  assert.equal(video.plays, 1);
  page.select('other');
  assert.equal(feedbackSetupGroup.hidden, true);
  assert.match(text.placeholder, /experience/);
  page.select('bug');
  assert.equal(feedbackSetupGroup.hidden, false);
  assert.match(setup.placeholder, /WASAPI Exclusive/);
  page.toggle();
  assert.equal(page.document.documentElement.lang, 'ja');
  assert.equal(video.textTracks[0].mode, 'disabled');
});

for (const url of [issues + '/42', 'javascript:alert(1)', issues + '/../99']) {
  test('201 resets fields and links only to issue 42 for ' + url, async () => {
    const page = mount(201, { number: 42, url });
    page.setup.value = 'Windows 11';
    page.select('wish');
    page.text.value = 'Save my EQ presets';
    const pending = page.submit();
    assert.equal(page.feedbackSubmitBtn.disabled, true);
    await page.submit();
    await pending;
    assert.equal(page.requests.length, 1);
    const [request] = page.requests;
    assert.equal(request.url, relay);
    assert.equal(request.method, 'POST');
    assert.equal(request.headers['Content-Type'], 'application/json');
    assert.deepEqual(JSON.parse(request.body), {
      kind: 'wish', text: 'Save my EQ presets', setup: '', site: '',
    });
    assert.equal(page.feedbackSubmitBtn.disabled, false);
    assert.equal(page.text.value, '');
    assert.equal(page.setup.value, '');
    assert.equal(page.feedbackSetupGroup.hidden, false);
    assert.match(page.text.placeholder, /操作/);
    assert.match(page.feedbackStatus.textContent, /登録しました/);
    checkLink(page.feedbackStatus, issues + '/42', '#42');
    page.toggle();
    assert.match(page.feedbackStatus.textContent, /Posted/);
    checkLink(page.feedbackStatus, issues + '/42', '#42');
  });
}

for (const [status, data, ja, en] of [
  [429, { why: 'slow' }, /送信間隔/, /wait a moment/],
  [429, { why: 'full' }, /受付上限/, /submission limit/],
  [502, { why: 'github' }, /確認できません/, /could not confirm/],
  [201, { number: -1, url: 'javascript:alert(1)' }, /確認できません/, /could not confirm/],
  [0, new Error('offline'), /確認できません/, /could not confirm/],
]) {
  test('preserve draft and offer Issues link on ' + status + ' ' + (data.why || 'error'), async () => {
    const page = mount(status, data);
    page.text.value = 'Playback stops';
    page.setup.value = 'Windows 11';
    await page.submit();
    assert.equal(JSON.parse(page.requests[0].body).setup, 'Windows 11');
    assert.equal(page.text.value, 'Playback stops');
    assert.equal(page.setup.value, 'Windows 11');
    assert.equal(page.text.readOnly, false);
    assert.equal(page.feedbackSubmitBtn.disabled, false);
    assert.match(page.feedbackStatus.textContent, ja);
    checkLink(page.feedbackStatus, issues, 'GitHub Issues');
    page.toggle();
    assert.match(page.feedbackStatus.textContent, en);
    checkLink(page.feedbackStatus, issues, 'GitHub Issues');
  });
}

test('short padded text shows length message without calling relay or linking Issues', async () => {
  const page = mount(400, { why: 'form' });
  for (const sample of ['abc   ', 'a   b']) {
    page.text.value = sample;
    await page.submit();
    assert.equal(page.requests.length, 0);
    assert.equal(page.feedbackSubmitBtn.disabled, false);
    assert.match(page.feedbackStatus.textContent, /5文字以上/);
    assert.equal(page.feedbackStatus.children.find(child => child.tagName === 'a'), undefined);
    page.toggle();
    assert.match(page.feedbackStatus.textContent, /at least 5 non-space characters/);
    assert.equal(page.feedbackStatus.children.find(child => child.tagName === 'a'), undefined);
    page.toggle();
  }
});

for (const [answer, latest] of [
  ['status 403', async () => ({ ok: false, status: 403 })],
  ['no answer', async () => { throw new TypeError('offline'); }],
]) {
  test('downloads stay direct and sized when the GitHub API gives ' + answer, async () => {
    const page = mount(undefined, undefined, latest);
    await new Promise(setImmediate);
    const file = downloads + 'v0.2.5/UltraFastYT-v0.2.5-windows-x86_64.zip';
    assert.equal(page.primaryDownloadBtn.href, file);
    assert.equal(page.headerDownloadBtn.href, file);
    assert.equal(page.footerDownloadBtn.href, file);
    assert.ok(page.primaryDownloadMeta.textContent.includes('19.4 MB'));
    for (const [platform, name, size] of [
      ['mac-arm64', 'aarch64-apple-darwin.tar.gz', '19.5 MB'],
      ['mac-x64', 'x86_64-apple-darwin.tar.gz', '20.9 MB'],
      ['linux-x64', 'x86_64-unknown-linux-gnu.tar.gz', '25.4 MB'],
    ]) {
      page.platformSelect.value = platform;
      page.platformSelect.fire('change');
      assert.equal(page.primaryDownloadBtn.href, downloads + 'v0.2.5/UltraFastYT-v0.2.5-' + name);
      assert.ok(page.primaryDownloadMeta.textContent.includes(size), platform);
    }
  });
}

test('a newer release from the GitHub API replaces the built-in one', async () => {
  const name = 'UltraFastYT-v9.9.9-windows-x86_64.zip';
  const page = mount(undefined, undefined, async () => ({
    ok: true,
    json: async () => [{
      tag_name: 'v9.9.9', published_at: '2030-01-01T00:00:00Z', html_url: downloads,
      assets: [{ name, size: 10485760, browser_download_url: downloads + 'v9.9.9/' + name }],
    }],
  }));
  await new Promise(setImmediate);
  assert.equal(page.primaryDownloadBtn.href, downloads + 'v9.9.9/' + name);
  assert.match(page.primaryDownloadMeta.textContent, /v9\.9\.9.*10\.0 MB/);
});

const repo = file => fs.readFileSync(path.join(root, file), 'utf8');
const constant = name => vm.runInNewContext(app.match(new RegExp('const ' + name + ' = (Object\\.freeze\\(\\{[\\s\\S]*?\\n  \\}\\));'))[1]);
const words = constant('I18N');

test('the page ships the Japanese dictionary as its text and labels', () => {
  assert.deepEqual(Object.keys(words.ja), Object.keys(words.en));
  for (const [, key, text] of html.matchAll(/data-i18n="([^"]+)"[^>]*>([^<]*)</g)) {
    assert.equal(decode(text), words.ja[key], key);
  }
  const labels = [...html.matchAll(/aria-label="([^"]+)"[^>]*? data-i18n-label="([^"]+)"/g)];
  assert.equal(labels.length, html.match(/data-i18n-label=/g).length);
  for (const [, label, key] of labels) {
    assert.equal(label, words.ja[key], key);
    assert.notEqual(words.en[key], label, key);
  }
});

test('the four screens have a localized description and alternative text', () => {
  const screens = constant('SCREENS');
  assert.deepEqual([...html.matchAll(/id="deck-(\w+)"/g)].map(match => match[1]), Object.keys(screens));
  for (const { src, alt, text } of Object.values(screens)) {
    assert.ok(fs.statSync(path.join(docs, src)).size > 0, src);
    for (const lang of ['ja', 'en']) assert.ok(words[lang][alt].length > 20 && words[lang][text].length > 20, alt);
  }
  assert.ok(html.includes(`alt="${words.ja.galStageAlt}"`));
});

test('the page equalizer uses the filter, bands and presets of the app', () => {
  const eq = constant('EQ');
  const dsp = repo('crates/rytm-audio/src/dsp.rs');
  assert.equal(eq.q, Number(dsp.match(/const PEAKING_Q: f64 = ([\d.]+);/)[1]));
  const presets = [...repo('crates/rytm-gpui/src/views/eq.rs').matchAll(/"([A-Z][\w ]+)",\s*"([^"]+)",\s*\[([-\d.,\s]+)\]/g)];
  const names = Object.keys(eq.presets).filter(name => name !== 'flat');
  assert.equal(presets.length, names.length);
  assert.ok(eq.presets.flat.every(gain => gain === 0));
  names.forEach((name, index) => {
    const label = 'eq' + name[0].toUpperCase() + name.slice(1);
    const [, english, japanese, gains] = presets[index];
    assert.equal(words.en[label], english);
    assert.equal(words.ja[label], japanese);
    assert.deepEqual([...eq.presets[name]], gains.split(',').map(Number));
    assert.equal(eq.presets[name].length, eq.hz.length);
  });
});

test('the tool index matches the API contract', () => {
  const listed = html.match(/<div class="tools"[\s\S]*?<\/dl>/)[0].split('data-i18n="toolsRes"')[0];
  const shown = [...listed.matchAll(/<code( data-ui-tool)?>([a-z_]+)<\/code>/g)];
  const contract = repo('docs/API_CONTRACT.md').match(/Exposed tools \(21\): ([^\n]+)/)[1];
  assert.deepEqual(shown.map(match => match[2]).sort(), [...contract.matchAll(/`([a-z_]+)`/g)].map(match => match[1]).sort());
  assert.deepEqual(shown.filter(match => match[1]).map(match => match[2]), ['ui_snapshot', 'ui_act']);
});

test('installer options exist in the installers', () => {
  for (const [script, flags] of [['install.ps1', ['-MusicOnly', '-NoStartup']], ['install.sh', ['--musiconly', '--no-startup']]]) {
    const source = repo(script);
    for (const flag of flags) {
      assert.ok(app.includes(`'${flag}'`), flag);
      assert.ok(source.includes(flag.startsWith('--') ? flag : '$' + flag.slice(1)), flag);
    }
  }
});

test('the install command adds no autostart until someone turns the switch off', () => {
  const tabs = ['powershell', 'unix', 'source'].map(name => Object.assign(element('button'), {
    id: 'install-' + name, dataset: { tab: name }, getAttribute: () => 'installPanel', setAttribute() {},
  }));
  const page = mount(undefined, undefined, undefined, {
    installTabs: Object.assign(element('div'), { querySelectorAll: () => tabs }),
    installPanel: Object.assign(element('div'), { setAttribute() {} }),
    installCommandCode: element('code'),
    optNoStartup: element('input'),
    optMusicOnly: element('input'),
  });
  const command = () => page.installCommandCode.textContent;
  const turn = (input, checked) => {
    input.checked = checked;
    input.fire('change');
  };
  const choose = platform => {
    page.platformSelect.value = platform;
    page.platformSelect.fire('change');
  };
  assert.match(html, /id="optNoStartup" checked>/);
  assert.equal(page.optNoStartup.checked, true);
  assert.match(command(), /install\.ps1'\)\)\) -NoStartup$/);
  assert.equal(command(), decode(html.match(/<code id="installCommandCode">([^<]+)</)[1]));
  choose('linux-x64');
  assert.match(command(), /install\.sh \| bash -s -- --no-startup$/);
  turn(page.optMusicOnly, true);
  assert.match(command(), / -s -- --musiconly --no-startup$/);
  turn(page.optNoStartup, false);
  assert.match(command(), / -s -- --musiconly$/);
  turn(page.optMusicOnly, false);
  assert.match(command(), /install\.sh \| bash$/);
  choose('win-x64');
  assert.match(command(), /install\.ps1'\)\)\)$/);
});

test('choosing a system anywhere changes the button, the setup steps and the install command together', () => {
  const tab = (id, name, panel) => Object.assign(element('button'), {
    id, dataset: { tab: name }, getAttribute: () => panel, setAttribute(key, value) { this[key] = value; },
    closest() { return this; },
  });
  const systems = ['Windows', 'Mac', 'Linux'];
  const setup = systems.map(os => tab('setup-' + os, os, 'setupPanel'));
  const steps = systems.map(setup => Object.assign(element('dl'), { dataset: { setup } }));
  const installers = ['powershell', 'unix', 'source'].map(name => tab('install-' + name, name, 'installPanel'));
  const list = tabs => Object.assign(element('div'), { querySelectorAll: () => tabs });
  const page = mount(undefined, undefined, undefined, {
    setupTabs: list(setup), setupPanel: tab('setupPanel'), installTabs: list(installers), installPanel: tab('installPanel'),
    installCommandCode: element('code'), optNoStartup: element('input'), optMusicOnly: element('input'),
  }, { '[data-setup]': steps });
  const shown = () => ({
    steps: steps.filter(node => !node.hidden).map(node => node.dataset.setup),
    tab: setup.find(node => node['aria-selected'] === 'true').dataset.tab,
    file: page.primaryDownloadBtn.href.split('UltraFastYT-v0.2.5-')[1],
    select: page.platformSelect.value,
    script: page.installCommandCode.textContent.match(/install\.\w+/)[0],
  });
  const windows = { steps: ['Windows'], tab: 'Windows', file: 'windows-x86_64.zip', select: 'win-x64', script: 'install.ps1' };
  assert.deepEqual(shown(), windows);
  page.platformSelect.value = 'mac-x64';
  page.platformSelect.fire('change');
  const intel = { steps: ['Mac'], tab: 'Mac', file: 'x86_64-apple-darwin.tar.gz', select: 'mac-x64', script: 'install.sh' };
  assert.deepEqual(shown(), intel);
  page.setupTabs.fire('click', { target: setup[1] });
  assert.deepEqual(shown(), intel, 'the tab of the same system keeps the Intel build');
  page.setupTabs.fire('click', { target: setup[2] });
  assert.deepEqual(shown(), { steps: ['Linux'], tab: 'Linux', file: 'x86_64-unknown-linux-gnu.tar.gz', select: 'linux-x64', script: 'install.sh' });
  page.setupTabs.fire('click', { target: setup[0] });
  assert.deepEqual(shown(), windows);
});

test('the setup steps and the trust links are in the page without the script', () => {
  for (const [os, command] of [['Windows', 'winget install Gyan.FFmpeg'], ['Mac', 'brew install mpv'], ['Linux', 'sudo apt install mpv ffmpeg']]) {
    const steps = html.match(new RegExp(`<dl class="facts" data-setup="${os}">[\\s\\S]*?</dl>`))[0];
    assert.ok(steps.includes(command), os);
    assert.doesNotMatch(steps, / hidden/, os);
  }
  const repository = issues.replace('/issues', '');
  for (const target of ['/actions/workflows/release.yml', '/blob/main/.github/workflows/release.yml', '/releases/download/v0.2.5/SHA256SUMS.txt', '/blob/main/LICENSE']) {
    assert.ok(html.includes(`href="${repository}${target}"`), target);
  }
});

test('the file table links straight to the files of this version without the script', () => {
  const version = repo('Cargo.toml').match(/^version = "([^"]+)"/m)[1];
  const links = [...html.matchAll(/data-dl-edition="(\w+)" title="([^"]+)" href="([^"]+)"/g)];
  assert.equal(links.length, 8);
  for (const [, edition, name, href] of links) {
    assert.ok(name.startsWith('UltraFastYT-v' + version + '-'), name);
    assert.equal(name.includes('-musiconly.'), edition === 'musiconly', name);
    assert.equal(href, downloads + 'v' + version + '/' + name);
  }
});

test('both navigations lead to the same four sections in page order', () => {
  const sections = [...html.matchAll(/<section[^>]* id="([\w-]+)"/g)].map(match => match[1]);
  for (const name of ['top-nav', 'mob-nav']) {
    const nav = html.match(new RegExp(`<nav class="${name}"[\\s\\S]*?</nav>`))[0];
    const targets = [...nav.matchAll(/href="#([\w-]+)"/g)].map(match => match[1]);
    assert.deepEqual(targets, ['memory', 'sound', 'gallery', 'download'], name);
    assert.deepEqual(sections.filter(id => targets.includes(id)), targets, name);
  }
});

test('memory bars match the figures beside them, and playback is not sold as half of Chrome', () => {
  const bars = [...html.matchAll(/<div class="bar[^>]*style="--mb: ([\d.]+)(?:; --up-to: ([\d.]+))?">[\s\S]*?<strong[^>]*>([^<]+)</g)];
  assert.equal(bars.length, 3);
  for (const [, from, to, shown] of bars) {
    assert.deepEqual(shown.match(/[\d.]+/g).map(Number), [from, to].filter(Boolean).map(Number));
  }
  const [idle, playing, chrome] = bars.map(([, from]) => Number(from));
  assert.ok(idle < chrome * 0.2 && playing < chrome * 0.25);
  for (const text of [html, ...Object.values(words.ja), ...Object.values(words.en)]) {
    assert.doesNotMatch(text, /半分(?:以下|未満)|(?:under|below|less than) half/i);
    assert.doesNotMatch(text, /約半分|roughly half/i);
  }
});

test('the V demo switches its screen, and dragging the waveform opens the video there', () => {
  const part = (tagName, dataset = {}) => Object.assign(element(tagName), {
    dataset, style: { setProperty() {} }, setAttribute(name, value) { this[name] = value; },
  });
  const page = mount(undefined, undefined, undefined, {
    tape: part('div', { mode: 'cinema' }), tapeKey: part('button'), tapeRange: part('input'),
    tapeWave: part('path'), tapeFrame: part('i'), tapeTime: part('b'), tapeClock: part('span'), dockClock: part('span'),
  });
  assert.equal(page.tapeTime.textContent, '0:41');
  page.tapeKey.fire('click');
  assert.equal(page.tape.dataset.mode, 'music');
  assert.equal(page.tapeKey['aria-pressed'], 'false');
  page.tapeRange.value = 86;
  page.tapeRange.fire('input');
  assert.equal(page.tape.dataset.mode, 'cinema');
  for (const shown of [page.tapeTime, page.tapeClock, page.dockClock]) assert.equal(shown.textContent, '1:26');
  page.toggle();
  assert.equal(page.tapeTime.textContent, '1:26');
});

test('every asset the page names is in the repository', () => {
  const names = new Set([html, app, read('styles.css')].join('').match(/assets\/[\w@.-]+\.\w+/g));
  assert.ok(names.size > 15);
  for (const name of names) assert.ok(fs.statSync(path.join(docs, name)).size > 0, name);
});

test('URL parameters select allowlisted axis and screen and reject untrusted values', () => {
  function boot(search) {
    const modeKey = element('button');
    const galleryImage = Object.assign(element('img'), { getAttribute(name) { return this[name]; } });
    const galleryFull = element('a');
    const galleryDesc = element('p');
    const panel = element('div');
    const deckTabs = Object.assign(element('div'), {
      tabs: ['stage', 'eq', 'copilot', 'home'].map(name =>
        Object.assign(element('button'), { id: 'deck-' + name, dataset: { tab: name }, getAttribute: () => 'deckPanel' })),
      querySelectorAll() { return this.tabs; },
    });
    const nodes = {
      langToggle: element('button'),
      promoVideo: Object.assign(element('video'), { textTracks: [{}] }),
      promoSoundBtn: element('button'),
      feedbackForm: Object.assign(element('form'), { elements: { kind: [], text: element('textarea'), setup: element('input'), site: element('input') } }),
      feedbackText: element('textarea'),
      feedbackSetup: element('input'),
      feedbackSetupGroup: element('div'),
      feedbackSubmitBtn: element('button'),
      feedbackStatus: element('p'),
      modeKey,
      keysSwitch: element('input'),
      deckTabs,
      deckPanel: panel,
      galleryImage,
      galleryFull,
      galleryDesc,
    };
    nodes.feedbackForm.elements.kind.value = 'bug';
    for (const tab of deckTabs.tabs) tab.setAttribute = () => {};
    modeKey.setAttribute = function(name, value) { this[name] = value; };
    panel.setAttribute = () => {};
    const document = {
      documentElement: element('html'),
      getElementById: id => nodes[id] || null,
      querySelectorAll: () => [],
      addEventListener: () => {},
      createElement: element,
    };
    vm.runInNewContext(app, {
      document, navigator: {}, URLSearchParams, AbortController, AbortSignal,
      window: { location: { search, pathname: '/', hash: '' }, setTimeout, clearTimeout, addEventListener: () => {} },
      fetch: async () => ({ ok: false }),
    });
    return { root: document.documentElement, galleryImage };
  }
  const active = boot('?axis=cinema&shot=eq');
  assert.equal(active.root.dataset.mode, 'cinema');
  assert.equal(active.galleryImage.src, 'assets/screen-eq.png');
  const rejected = boot('?axis=evil&shot=__proto__');
  assert.equal(rejected.root.dataset.mode, 'music');
  assert.equal(rejected.galleryImage.src, 'assets/screen-stage.png');
  assert.equal(boot('').galleryImage.src, 'assets/screen-home.png');
});
