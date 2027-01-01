const test = require('node:test');
const assert = require('node:assert/strict');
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
const relay = 'https://ultrafastyt-post.studioyebisu.workers.dev/';

test('site uses current fallbacks and local video assets', () => {
  const version = fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8').match(/^version = "([^"]+)"/m)[1];
  const dotted = version.replaceAll('.', ',');
  const forbiddenDashes = /[\u2012-\u2015\u2e3a\u2e3b\ufe58]/;
  assert.doesNotMatch(fs.readFileSync(__filename, 'utf8'), forbiddenDashes);
  for (const source of [html, app, read('styles.css')]) {
    assert.doesNotMatch(source, forbiddenDashes);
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
    fire(type) {
      return listeners[type]({ currentTarget: this, preventDefault() {} });
    },
  };
}

function mount(status, data) {
  const copy = Object.fromEntries(keys.map(key => [key, element('span')]));
  for (const [key, node] of Object.entries(copy)) node.dataset.i18n = key;
  const nodes = {};
  for (const id of ['langToggle', 'promoVideo', 'promoSoundBtn', 'feedbackForm', 'feedbackText',
    'feedbackSetup', 'feedbackSetupGroup', 'feedbackSubmitBtn', 'feedbackStatus']) {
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
    querySelectorAll: selector => selector === '[data-i18n]' ? Object.values(copy) : [],
    createElement: element,
  };
  const requests = [];
  vm.runInNewContext(app, {
    document, navigator: {}, URLSearchParams, AbortController, AbortSignal,
    window: { location: { search: '' }, setTimeout, clearTimeout },
    async fetch(url, options) {
      if (url.startsWith('https://api.github.com/')) return { ok: false };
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
  page.text.value = 'abc   ';
  await page.submit();
  assert.equal(page.requests.length, 0);
  assert.equal(page.feedbackSubmitBtn.disabled, false);
  assert.match(page.feedbackStatus.textContent, /5文字以上/);
  assert.equal(page.feedbackStatus.children.find(child => child.tagName === 'a'), undefined);
  page.toggle();
  assert.match(page.feedbackStatus.textContent, /at least 5 non-space characters/);
  assert.equal(page.feedbackStatus.children.find(child => child.tagName === 'a'), undefined);
});
