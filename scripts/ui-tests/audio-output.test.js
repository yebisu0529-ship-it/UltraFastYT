"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const { readUi, settle } = require("./harness.js");

function setup(locale = "en", selected = "default") {
  const pending = [];
  const nodes = {};
  const body = {
    querySelector(selector) {
      const key = selector.slice(4);
      return nodes[key] ||= {
        value: key === "AudioDevice" ? selected : "",
        textContent: "",
        isConnected: true,
        addEventListener(event, fn) { this[event] = fn; },
        replaceChildren(...children) { this.options = children; }
      };
    }
  };
  const sandbox = vm.createContext({
    document: { createElement: () => ({}) },
    window: {}, navigator: { language: locale },
    localStorage: { getItem: () => locale, setItem() {} },
  });
  vm.runInContext(readUi("js/i18n.js"), sandbox);
  const app = sandbox.window.RYTM;
  app.api = {
    retryAudioOutput: () => new Promise((resolve) => {
      pending.push({ retry: true, resolve: (devices) => resolve({ devices }) });
    }),
    getAudioDevices: () => new Promise((resolve, reject) => {
      pending.push({ resolve: (devices) => resolve({ devices }), reject });
    })
  };
  vm.runInContext(readUi("js/audio-output.js"), sandbox);
  const update = app.audioOutput.mount(body);
  const sync = (revision, output, device = "Sound", browser = false) =>
    update({ output_revision: revision, output_device: device }, { output }, browser);
  return { pending, nodes, sync };
}

const stereo = { sample_rate_hz: 44100, channels: 2, bluetooth: true, exclusive: true };

test("Bluetooth reports actual app PCM and changes the hint as the route changes", () => {
  const { nodes, sync, pending } = setup();
  sync(1, { ...stereo, bluetooth_headroom: true });
  assert.match(nodes.OutputDetails.textContent, /Bluetooth · 44.1 kHz · Stereo .*−2 dBTP/);
  assert.doesNotMatch(nodes.OutputDetails.textContent, /lossless|aptX|AAC|A2DP|LDAC/i);
  assert.match(nodes.OutputHint.textContent, /microphone/);
  sync(1, { ...stereo, stereo_preferred: true });
  assert.match(nodes.OutputHint.textContent, /codec/);
  assert.doesNotMatch(nodes.OutputDetails.textContent, /dBTP/);
  sync(1, { ...stereo, sample_rate_hz: 16000, channels: 1, exclusive: false, voice: true });
  assert.match(nodes.OutputDetails.textContent, /16 kHz · Mono · Shared/);
  assert.match(nodes.OutputHint.textContent, /stereo output/);
  sync(1, { sample_rate_hz: 48000, channels: 2 });
  assert.equal(nodes.OutputHint.textContent, "");
  assert.equal(nodes.OutputDetails.textContent, "48 kHz · Stereo · Shared");
  assert.equal(pending.length, 1);
});

test("browser playback, no device and old snapshots cannot advertise stale Bluetooth output", () => {
  const { nodes, sync } = setup("ja");
  sync(7, stereo);
  assert.match(nodes.OutputDetails.textContent, /ステレオ/);
  sync(8, stereo, "device", true);
  assert.equal(nodes.OutputName.textContent, "ブラウザー再生");
  assert.equal(nodes.OutputDetails.textContent, "");
  assert.match(nodes.OutputHint.textContent, /ネイティブ/);
  sync(9, null, "Headless Clock");
  assert.match(nodes.OutputHint.textContent, /一覧/);
  sync(10, null, "Line Out");
  assert.equal(nodes.OutputName.textContent, "Line Out");
  assert.equal(nodes.OutputDetails.textContent + nodes.OutputHint.textContent, "");
});

test("refresh reopens a missing native device only on request, without saving a pending edit", async () => {
  const { nodes, sync, pending } = setup("ja", "not-saved");
  sync(1, null, "Headless Clock");
  assert.equal(pending[0].retry, undefined);
  pending[0].resolve([]);
  await settle();
  nodes.RefreshAudio.click();
  assert.equal(pending[1].retry, true);
  pending[1].resolve([{ id: "returned", name: "DAC" }]);
  await settle();
  assert.equal(nodes.AudioDevice.value, "not-saved");
  sync(2, null, "Headless Clock", true);
  pending[2].resolve([]);
  await settle();
  nodes.RefreshAudio.click();
  assert.equal(pending[3].retry, undefined);
});

test("hotplug ignores late replies and keeps the choice made while refreshing", async () => {
  const { nodes, sync, pending } = setup();
  sync(0);
  sync(1);
  pending[0].resolve([{ id: "stale", name: "Old route" }]);
  await settle();
  assert.equal(nodes.RefreshAudio.disabled, true);
  nodes.AudioDevice.value = "new";
  pending[1].resolve([
    { id: "default", name: "Do not duplicate" },
    { id: "new", name: "Amp <em>1</em>", mix_channels: 2, mix_rate_hz: 96000 },
    { id: "new", name: "Duplicate" }
  ]);
  await settle();
  assert.equal(nodes.RefreshAudio.disabled, false);
  assert.deepEqual(nodes.AudioDevice.options.map((v) => v.value), ["default", "new"]);
  assert.equal(nodes.AudioDevice.options[1].textContent, "Amp <em>1</em> · 96 kHz · Stereo");
  assert.equal(nodes.AudioDevice.value, "new");
  nodes.RefreshAudio.click();
  pending[2].reject(new Error("offline"));
  await settle();
  assert.equal(nodes.AudioError.hidden, false);
  assert.equal(nodes.AudioDevice.value, "new");
  nodes.RefreshAudio.click();
  pending[3].resolve([]);
  await settle();
  assert.equal(nodes.AudioError.hidden, true);
  assert.equal(nodes.AudioDevice.value, "new");
  assert.match(nodes.AudioDevice.options[1].textContent, /disconnected/);
});

test("an offline pin keeps its private ID out of labels, stale requests cannot replace controls", async () => {
  const { nodes, sync, pending } = setup("en", "wasapi:private-id");
  sync(5);
  pending[0].resolve([]);
  await settle();
  assert.equal(nodes.AudioDevice.value, "wasapi:private-id");
  assert.doesNotMatch(nodes.AudioDevice.options[1].textContent, /private-id/);
  sync(6);
  nodes.AudioDevice.isConnected = false;
  pending[1].resolve([{ id: "x", name: "Stale" }]);
  await settle();
  assert.equal(nodes.AudioDevice.options.length, 2);
});

test("native audio changes use one settings write, keeping the legacy quality field untouched", () => {
  const app = readUi("js/app.js");
  assert.match(app, /bluetooth_music_mode: body\.querySelector\("#cfgBluetoothMusic"\)/);
  assert.doesNotMatch(app, /cfgQuality|api\.setAudioOutput\(/);
  assert.match(readUi("index.html"), /js\/audio-output\.js[\s\S]*js\/app\.js/);
});
