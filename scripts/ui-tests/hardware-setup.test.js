"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi } = require("./harness.js");
const { openPage, createServer, settle } = require("./youtube-page.js");

const usb = {
  id: "usb", name: "USB DAC", interface_kind: "usb",
  mix_rate_hz: 48000, mix_channels: 2, supports_exclusive: true
};

const windowsInstall = "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1 -Backend";
const commands = { cuda128: `${windowsInstall} cu128`, cuda126: `${windowsInstall} cu126`, cpu: `${windowsInstall} cpu` };

const windows = {
  os: "windows", arch: "x86_64", cpu_brand: "AMD Ryzen 7 7700", logical_cores: 16, total_ram_mb: 32300, free_disk_mb: 102400,
  gpus: [{ name: "NVIDIA Blackwell", vendor: "nvidia", vram_mb: 16384, compute_capability: [12, 0] }],
  active_audio_device: usb, audio_devices: [usb],
  recommended_audio_profile: "studio_balanced", os_mix_resample_hint_hz: 44100,
  bluetooth_handsfree_warning: true,
  recommended_sheetsage_tier: "cuda128",
  sheetsage_install_commands: { ...commands, mps: null },
  sheetsage_status: { installed: true, device: "cpu", license: "CC BY-NC 4.0 (fixture)" }
};

function createHardwareClient() {
  const context = vm.createContext({
    window: { location: { search: "", protocol: "http:" } },
    sessionStorage: { getItem: () => null }, URLSearchParams, URL, setInterval: () => 0
  });
  vm.runInContext(readUi("js/api.js"), context);
  return context.window.RYTM.api;
}

function createSetupPage({ mode = "live", config = { hardware_setup_completed: false }, diagnosis = windows } = {}) {
  const page = openPage({ axis: "youtube", server: createServer({ locale: "en", ...config }) });
  const init = page.api.init;
  page.api.init = async () => {
    page.emit("connection", { mode });
    return init();
  };
  page.requests = [];
  const client = createHardwareClient();
  client.request = async (method, path, body) => {
    page.requests.push(JSON.parse(JSON.stringify({ method, path, body })));
    if (method === "GET") return diagnosis;
    const next = { ...page.server.settings, hardware_setup_completed: true };
    if (!body.dismiss_only) {
      next.audio_profile = body.audio_profile;
      next.eq = { ...next.eq, pure_direct: body.audio_profile === "bit_perfect" };
      if (body.set_audio_output_device) next.audio_output_device = body.audio_output_device;
      next.sheetsage = {
        ...next.sheetsage,
        enabled: body.enable_sheetsage, preferred_tier: body.sheetsage_tier,
        ...(body.sheetsage_idle_unload_secs != null ? { idle_unload_secs: body.sheetsage_idle_unload_secs } : {})
      };
    }
    page.server.settings = next;
    return next;
  };
  page.api.getHardwareDiagnosis = client.getHardwareDiagnosis.bind(client);
  page.api.applyHardwareSetup = client.applyHardwareSetup.bind(client);
  page.isSetupOpen = () => page.$("setupModal").classList.contains("open");
  page.boot = async () => {
    await page.app.boot();
    await settle(8);
    return page;
  };
  return page;
}

for (const [mode, config, expected] of [
  ["live", { hardware_setup_completed: false }, true],
  ["live", { hardware_setup_completed: true }, false],
  ["live", {}, false],
  ["preview", { hardware_setup_completed: false }, false],
  ["offline", { hardware_setup_completed: false }, false]
]) {
  test(`hardware setup auto-open in ${mode} with completion ${config.hardware_setup_completed}`, async () => {
    const page = await createSetupPage({ mode, config }).boot();
    assert.equal(page.isSetupOpen(), expected);
    assert.deepEqual(page.requests, expected ? [{ method: "GET", path: "/api/system/hardware" }] : []);
  });
}

test("first-run setup recommends a sound profile and keeps the Bluetooth warning on Bit Perfect", async () => {
  const page = await createSetupPage().boot();
  const { $ } = page;
  assert.match($("setupModalBody").textContent, /USB DAC · 48 kHz · Stereo · Exclusive playback available/);
  assert.equal($("setupProfile-studio_balanced").getAttribute("aria-pressed"), "true");
  assert.match($("setupProfile-studio_balanced").textContent, /Recommended/);
  assert.match($("setupResample").textContent, /44\.1 kHz audio to 48 kHz/);
  assert.match($("setupHandsFree").textContent, /Bluetooth Hands-Free.*mono/);
  $("setupProfile-bit_perfect").click();
  assert.equal($("setupProfile-bit_perfect").getAttribute("aria-pressed"), "true");
  assert.match($("setupProfile-bit_perfect").textContent, /Other apps are muted/);
  assert.equal($("setupResample"), null);
  assert.ok($("setupHandsFree"));
  page.rytm.i18n.setLocale("ja");
  assert.match($("setupModalBody").textContent, /レジストリ/);
  assert.equal($("setupProfile-bit_perfect").getAttribute("aria-pressed"), "true");
});

test("the resample tip does not present the detected 44.1 kHz mix as its destination", async () => {
  const diagnosis = { ...windows, active_audio_device: { ...usb, mix_rate_hz: 44100 } };
  const page = await createSetupPage({ diagnosis }).boot();
  assert.match(page.$("setupResample").textContent, /44\.1 kHz audio to 48 kHz/);
});

test("manual setup keeps the configured profile or derives it from the current output", async () => {
  for (const [config, expected] of [
    [{ audio_profile: "wireless_safe" }, "wireless_safe"],
    [{ wasapi_exclusive: true }, "studio_balanced"],
    [{ eq: { pure_direct: true } }, "studio_balanced"],
    [{ wasapi_exclusive: true, eq: { pure_direct: true } }, "bit_perfect"]
  ]) {
    const page = await createSetupPage({ config: { hardware_setup_completed: true, ...config } }).boot();
    await page.rytm.app.openHardwareSetupModal();
    assert.equal(page.$(`setupProfile-${expected}`).getAttribute("aria-pressed"), "true");
  }
});

test("Windows offers CUDA, displays a mismatch command and copies the selected command", async () => {
  const page = await createSetupPage().boot();
  const { $ } = page;
  for (const tier of ["cuda128", "cuda126", "cpu", "skip_lightweight"]) assert.ok($(`setupTier-${tier}`));
  assert.equal($("setupTier-mps"), null);
  assert.match($("setupTier-cuda128").parentElement.textContent, /Recommended/);
  assert.match($("setupTier-cuda128").parentElement.textContent, /Blackwell/);
  assert.match($("setupTier-cuda126").parentElement.textContent, /RTX 20, 30, and 40/);
  assert.match($("setupTier-cpu").parentElement.textContent, /slower than a GPU/);
  assert.match($("setupTier-skip_lightweight").parentElement.textContent, /Chord charts stay off/);
  const css = readUi("styles/kodama.css");
  assert.match(css, /\.setup-tier-list\s*{[^}]*grid-template-columns:\s*repeat\(2,/);
  assert.match(css, /@media \(width < 560px\)\s*{\s*\.setup-tier-list\s*{[^}]*grid-template-columns:\s*minmax\(0, 1fr\)/);
  const command = () => page.doc.querySelector(".setup-cmd-box code")?.textContent;
  assert.equal(command(), commands.cuda128);
  const table = page.doc.querySelector(".setup-spec-table");
  assert.deepEqual(table.querySelectorAll("dt").map((item) => item.textContent), ["System", "CPU", "Memory", "Free disk", "GPU"]);
  assert.match(table.textContent, /AMD Ryzen 7 7700.*32 GiB.*100 GiB.*CC 12\.0/s);
  assert.match($("setupModalBody").textContent, /The installed engine runs on cpu\. Run this command in a terminal to switch\./);
  assert.match($("setupModalBody").textContent, /CC BY-NC 4\.0 \(fixture\)/);
  page.fire($("setupTier-cuda126"), "change");
  assert.equal(command(), commands.cuda126);
  $("setupCopy").click();
  await settle();
  assert.deepEqual(page.calls.copies, [commands.cuda126]);
  assert.match($("toastStack").textContent, /Install command copied/);
  page.fire($("setupTier-cpu"), "change");
  assert.equal(command(), undefined);
});

test("Apple Silicon offers MPS and CPU with no CUDA tiers", async () => {
  const mps = "bash scripts/install-sheetsage2.sh --backend mps";
  const diagnosis = {
    ...windows, os: "macos", arch: "aarch64",
    recommended_sheetsage_tier: "mps",
    sheetsage_install_commands: { cuda128: null, cuda126: null, mps, cpu: "install cpu" }
  };
  const page = await createSetupPage({ diagnosis }).boot();
  for (const tier of ["mps", "cpu", "skip_lightweight"]) assert.ok(page.$(`setupTier-${tier}`));
  for (const tier of ["cuda128", "cuda126"]) assert.equal(page.$(`setupTier-${tier}`), null);
  assert.match(page.$("setupTier-mps").parentElement.textContent, /M1 or newer/);
  assert.equal(page.doc.querySelector(".setup-cmd-box code").textContent, mps);
});

test("Apply posts the selected output, skip tier and disabled idle unload", async () => {
  const page = await createSetupPage({
    config: { hardware_setup_completed: false, sheetsage: { enabled: true } }
  }).boot();
  const { $ } = page;
  $("setupAudioDevice").value = "usb";
  page.fire($("setupAudioDevice"), "change");
  $("setupProfile-wireless_safe").click();
  page.fire($("setupTier-skip_lightweight"), "change");
  $("setupIdleUnload").checked = false;
  page.fire($("setupIdleUnload"), "change");
  $("setupApply").click();
  await settle(8);
  assert.deepEqual(page.requests.at(-1), {
    method: "POST", path: "/api/system/hardware/apply",
    body: {
      dismiss_only: false, audio_profile: "wireless_safe", set_audio_output_device: true,
      audio_output_device: "usb", sheetsage_tier: "skip_lightweight", enable_sheetsage: false,
      sheetsage_idle_unload_secs: 0
    }
  });
  assert.equal(page.app.state.config.sheetsage.enabled, false);
  assert.equal(page.isSetupOpen(), false);
});

test("Apply keeps the current output when untouched and defaults to five minutes", async () => {
  const page = await createSetupPage().boot();
  page.$("setupApply").click();
  await settle(8);
  assert.deepEqual(page.requests.at(-1).body, {
    dismiss_only: false, audio_profile: "studio_balanced", set_audio_output_device: false,
    audio_output_device: null, sheetsage_tier: "cuda128", enable_sheetsage: true,
    sheetsage_idle_unload_secs: 300
  });
});

test("reopened setup preserves a 15 minute timer and a disabled installed engine", async () => {
  const page = await createSetupPage({
    config: { hardware_setup_completed: true, sheetsage: { enabled: false, preferred_tier: "cpu", idle_unload_secs: 900 } }
  }).boot();
  await page.rytm.app.openHardwareSetupModal();
  assert.equal(page.$("setupIdleUnload").hasAttribute("checked"), true);
  assert.match(page.$("setupIdleUnload").parentElement.textContent, /15 min/);
  page.$("setupApply").click();
  await settle(8);
  const request = page.requests.at(-1).body;
  assert.equal(request.enable_sheetsage, false);
  assert.equal(Object.hasOwn(request, "sheetsage_idle_unload_secs"), false);
  assert.equal(page.app.state.config.sheetsage.idle_unload_secs, 900);
});

test("an offline pinned device stays selected until the user chooses the default", async () => {
  const id = 'offline "DAC" <img>';
  const page = await createSetupPage({ config: { hardware_setup_completed: true, audio_output_device: id } }).boot();
  await page.rytm.app.openHardwareSetupModal();
  const select = page.$("setupAudioDevice");
  const offline = select.querySelector("option[selected]");
  assert.equal(offline.getAttribute("value"), id);
  assert.equal(offline.textContent, `${id} (Offline)`);
  page.$("setupApply").click();
  await settle(8);
  assert.equal(page.requests.at(-1).body.set_audio_output_device, false);
  assert.equal(page.app.state.config.audio_output_device, id);

  await page.rytm.app.openHardwareSetupModal();
  page.$("setupAudioDevice").value = "";
  page.fire(page.$("setupAudioDevice"), "change");
  page.$("setupApply").click();
  await settle(8);
  assert.equal(page.requests.at(-1).body.set_audio_output_device, true);
  assert.equal(page.app.state.config.audio_output_device, null);
});

test("mini-player startup leaves hardware setup closed", async () => {
  const page = createSetupPage();
  page.api.bootstrap.mini = true;
  page.rytm.miniPlayer.setEnabled = (enabled) => { page.rytm.miniPlayer.enabled = enabled; };
  await page.boot();
  assert.equal(page.rytm.miniPlayer.enabled, true);
  assert.equal(page.isSetupOpen(), false);
  assert.deepEqual(page.requests, []);
});

test("an unknown installed device does not trigger a reinstall command", async () => {
  const page = await createSetupPage({ diagnosis: { ...windows, sheetsage_status: { installed: true, device: "" } } }).boot();
  assert.equal(page.doc.querySelector(".setup-cmd-box"), null);
  assert.match(page.$("setupModalBody").textContent, /CC BY-NC 4\.0 \(Non-Commercial\)/);
});

test("manual preview setup loads the hardware fixture and saves to preview config", async () => {
  const page = await createSetupPage({ mode: "preview" }).boot();
  const client = createHardwareClient();
  client.enablePreviewMode();
  page.api.getHardwareDiagnosis = client.getHardwareDiagnosis.bind(client);
  page.api.applyHardwareSetup = client.applyHardwareSetup.bind(client);
  await page.rytm.app.openHardwareSetupModal();
  assert.match(page.$("setupModalBody").textContent, /Preview speakers/);
  assert.match(page.$("setupModalBody").textContent, /SheetSage2 is not installed\. Run this command in a terminal to add it\./);
  assert.equal(page.doc.querySelector(".setup-cmd-box code").textContent, commands.cuda126);
  page.$("setupProfile-bit_perfect").click();
  page.$("setupApply").click();
  await settle(8);
  const config = await client.request("GET", "/api/settings");
  assert.equal(config.hardware_setup_completed, true);
  assert.equal(config.audio_profile, "bit_perfect");
  assert.equal(config.eq.pure_direct, true);
  assert.equal(page.isSetupOpen(), false);
});

test("stacked setup restores Settings focus and syncs EQ before another settings save", async () => {
  const page = await createSetupPage({ config: { hardware_setup_completed: true } }).boot();
  page.api.getCache = async () => null;
  page.rytm.audioOutput = { mount: () => () => {} };
  page.rytm.miniPlayer.sync = () => {};
  page.app.state.snapshot = { eq: { pure_direct: false } };
  page.rytm.eqStudio = {
    eq: { pure_direct: false },
    setEq(eq) { this.eq = eq; }
  };
  page.rytm.app.openSettingsModal();
  const output = page.$("cfgAudioDevice");
  output.options = output.querySelectorAll("option");
  const settings = page.$("settingsModal");
  const trigger = page.$("cfgAudioHardwareSetup");
  trigger.focus();
  trigger.click();
  await settle(8);
  assert.equal(settings.hasAttribute("inert"), true);
  page.$("setupProfile-bit_perfect").click();
  const card = page.doc.querySelector(".setup-modal-card");
  assert.equal(card.getAttribute("tabindex"), "-1");
  page.$("setupApply").focus();
  page.$("setupApply").click();
  assert.equal(card.getAttribute("aria-busy"), "true");
  assert.equal(page.doc.activeElement, card);
  page.key("Tab");
  assert.equal(page.doc.activeElement, card);
  await settle(8);
  assert.equal(settings.hasAttribute("inert"), false);
  assert.equal(card.hasAttribute("aria-busy"), false);
  assert.equal(page.doc.activeElement, trigger);
  assert.equal(page.app.state.config.eq.pure_direct, true);
  assert.equal(page.app.state.snapshot.eq.pure_direct, true);
  assert.equal(page.rytm.eqStudio.eq.pure_direct, true);
  page.$("cfgSaveBtn").click();
  await settle(8);
  assert.equal(page.server.settings.eq.pure_direct, true);
});

for (const [name, dismiss] of [
  ["Keep current", (page) => page.$("setupKeepCurrent").click()],
  ["Escape", (page) => page.key("Escape")],
  ["Close button", (page) => page.$("setupModalClose").click()],
  ["Backdrop", (page) => page.$("setupModal").click()]
]) {
  test(`${name} persists first-run dismissal`, async () => {
    const page = await createSetupPage().boot();
    dismiss(page);
    await settle(8);
    assert.deepEqual(page.requests.at(-1), {
      method: "POST", path: "/api/system/hardware/apply", body: { dismiss_only: true }
    });
    assert.equal(page.app.state.config.hardware_setup_completed, true);
    assert.equal(page.isSetupOpen(), false);
  });
}

test("setup escapes untrusted device, GPU and install command strings", async () => {
  const device = { ...usb, id: 'usb" onclick="bad', name: '<img src=x onerror="bad()">' };
  const gpu = '<svg onload="bad()">';
  const command = 'install <img src=x onerror="bad()">';
  const page = await createSetupPage({
    diagnosis: {
      ...windows, cpu_brand: "<img src=x>", active_audio_device: device, audio_devices: [device],
      gpus: [{ name: gpu, vendor: "nvidia" }],
      sheetsage_status: { installed: true, device: "<img src=x>", license: "<img src=license>" },
      sheetsage_install_commands: { ...commands, cuda128: command }
    }
  }).boot();
  const body = page.$("setupModalBody");
  assert.match(body.textContent, /<img src=x onerror="bad\(\)">/);
  assert.ok(body.textContent.includes(gpu));
  assert.equal(body.querySelector("code").textContent, command);
  assert.equal(body.querySelector("img, [onclick], [onload], [onerror]"), null);
  assert.equal(body.querySelectorAll("svg").length, 1);
  assert.match(body.querySelector(".setup-spec-table").textContent, /<img src=x>/);
  assert.match(body.textContent, /engine runs on <img src=x>/);
  assert.match(body.textContent, /<img src=license>/);
  assert.equal(body.querySelectorAll("option")[1].getAttribute("value"), device.id);
});

test("Retry recovers from diagnosis failure and a refresh preserves draft choices", async () => {
  const page = createSetupPage();
  const load = page.api.getHardwareDiagnosis;
  page.api.getHardwareDiagnosis = async () => { throw new Error("connection failed"); };
  await page.boot();
  assert.match(page.$("setupModalBody").textContent, /Could not check hardware/);
  page.api.getHardwareDiagnosis = load;
  page.$("setupRetry").click();
  await settle();
  page.$("setupProfile-wireless_safe").click();
  page.$("setupRefresh").click();
  await settle();
  assert.equal(page.$("setupProfile-wireless_safe").getAttribute("aria-pressed"), "true");
});

test("a diagnosis from an earlier opening cannot overwrite a newer response", async () => {
  const page = await createSetupPage({ config: { hardware_setup_completed: true } }).boot();
  const load = page.api.getHardwareDiagnosis;
  let resolve;
  page.api.getHardwareDiagnosis = () => new Promise((answer) => { resolve = answer; });
  const earlier = page.rytm.app.openHardwareSetupModal();
  assert.match(page.$("setupModalBody").textContent, /Checking hardware/);
  page.key("Escape");
  page.api.getHardwareDiagnosis = load;
  await page.rytm.app.openHardwareSetupModal();
  resolve({ ...windows, active_audio_device: { ...usb, name: "Stale device" } });
  await earlier;
  assert.match(page.$("setupModalBody").textContent, /USB DAC/);
  assert.doesNotMatch(page.$("setupModalBody").textContent, /Stale device/);
  assert.equal(page.requests.some(({ method }) => method === "POST"), false);
});
