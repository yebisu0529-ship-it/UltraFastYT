(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  function pcm(rate, channels, t) {
    const format = [];
    if (Number.isInteger(rate) && rate > 0) format.push(`${rate / 1000} kHz`);
    if (Number.isInteger(channels) && channels > 0) {
      format.push(channels === 1 ? t("output_mono") : channels === 2 ? t("output_stereo") : `${channels} ch`);
    }
    return format.join(" · ");
  }

  function describe(snap, path, browser, t) {
    if (browser) return [t("output_browser"), "", t("output_browser_hint")];
    if (snap?.output_device === "Headless Clock") {
      return [t("output_none"), "", t("output_none_hint")];
    }
    const device = snap?.output_device || t("audio_device_default");
    const out = path?.output;
    if (!out) return [device, "", ""];
    const details = [
      out.bluetooth && "Bluetooth",
      pcm(out.sample_rate_hz, out.channels, t),
      t(out.exclusive ? "audio_exclusive_active" : "output_shared"),
      out.bluetooth_headroom && t("output_peak_limit")
    ].filter(Boolean);
    const hint = out.voice ? t("output_voice_hint")
      : out.stereo_preferred ? t("output_stereo_hint")
      : out.bluetooth ? t("output_bluetooth_hint") : "";
    return [device, details.join(" · "), hint];
  }

  function choices(devices, desired, t) {
    const names = new Map([["default", t("audio_device_default")]]);
    for (const device of devices) {
      const id = device?.id;
      if (!id || names.has(id) || !device.name) continue;
      const format = pcm(device.mix_rate_hz, device.mix_channels, t);
      const detail = format ? ` · ${format}` : "";
      const suffix = device.supports_exclusive ? t("audio_device_exclusive_suffix") : "";
      names.set(id, `${device.name}${detail}${suffix}`);
    }
    if (!names.has(desired)) names.set(desired, t("output_saved_offline"));
    return names;
  }

  function mount(body) {
    const t = RYTM.i18n.t;
    const find = (key) => body.querySelector("#cfg" + key);
    const select = find("AudioDevice");
    const refresh = find("RefreshAudio");
    const error = find("AudioError");
    const fields = [find("OutputName"), find("OutputDetails"), find("OutputHint")];
    let revision;
    let request = 0;
    let missing = false;

    async function reload(retry = false) {
      const generation = ++request;
      refresh.disabled = true;
      error.hidden = true;
      try {
        const result = retry ? await RYTM.api.retryAudioOutput() : await RYTM.api.getAudioDevices();
        if (generation !== request || !select.isConnected) return;
        if (!Array.isArray(result?.devices)) throw new Error("devices");
        const desired = select.value || "default";
        const options = [];
        for (const [id, name] of choices(result.devices, desired, t)) {
          const option = document.createElement("option");
          option.value = id;
          option.textContent = name;
          options.push(option);
        }
        select.replaceChildren(...options);
        select.value = desired;
      } catch {
        if (generation === request && select.isConnected) error.hidden = false;
      } finally {
        if (generation === request) refresh.disabled = false;
      }
    }
    refresh.addEventListener("click", () => reload(missing));
    return (snapshot, path, browser) => {
      if (!select.isConnected) return;
      missing = !browser && snapshot?.output_device === "Headless Clock";
      const next = snapshot?.output_revision ?? 0;
      if (next !== revision) {
        revision = next;
        reload();
      }
      describe(snapshot, path, browser, t).forEach((text, i) => {
        if (fields[i].textContent !== text) fields[i].textContent = text;
      });
    };
  }

  RYTM.audioOutput = { mount };
})();
