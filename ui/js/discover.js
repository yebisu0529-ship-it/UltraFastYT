(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const MODES = [
    { id: "unheard_radar", key: "discover_mode_radar", fallback: "Unheard Radar" },
    { id: "new_artists", key: "discover_mode_new_artists", fallback: "New Artists Only" },
    { id: "taste_bridge", key: "discover_mode_bridge", fallback: "Taste Bridge" }
  ];

  const MOODS = [
    { id: "all", key: "discover_mood_all", fallback: "All Vibes" },
    { id: "night-drive", key: "discover_mood_night_drive", fallback: "Night Drive" },
    { id: "deep-focus", key: "discover_mood_deep_focus", fallback: "Deep Focus" },
    { id: "city-pop", key: "discover_mood_city_pop", fallback: "City Pop" },
    { id: "jazz", key: "discover_mood_jazz", fallback: "Jazz" },
    { id: "acoustic", key: "discover_mood_acoustic", fallback: "Acoustic" },
    { id: "indie", key: "discover_mood_indie", fallback: "Indie" },
    { id: "energy", key: "discover_mood_energy", fallback: "High Energy" }
  ];

  function t(key, vars, fallback, ja = fallback) {
    if (RYTM.i18n && typeof RYTM.i18n.t === "function") {
      const val = RYTM.i18n.t(key, vars);
      if (val && val !== key) return val;
    }
    let str = (RYTM.i18n?.getLocale?.() === "ja" ? ja : fallback) || key;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) {
        str = str.replaceAll(`{${k}}`, String(v));
      }
    }
    return str;
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  function escapeAttr(s) {
    return escapeHtml(s).replaceAll("'", "&#39;");
  }

  function fmtTime(ms) {
    const s = Math.max(0, Math.floor((ms || 0) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  class DiscoveryLabView {
    constructor() {
      this.container = null;
      this.hooks = {};
      this.mode = "unheard_radar";
      this.mood = "all";
      this.reroll = 0;
      this.loading = false;
      this.loadSeq = 0;
      this.abortController = null;
      this.lastError = null;
      // Fable P2: feed cache keyed by "mode:mood" with a 60s TTL so leaving
      // and re-entering Discovery Lab renders instantly instead of fetching
      // and rebuilding the same feed twice.
      this.feedCache = new Map();
      this.feed = {
        mode: "unheard_radar",
        mood: "all",
        excluded_known_count: 0,
        tracks: [],
        mixes: []
      };
      this.extraMixes = [];
      this.activeMix = null;
      this.playingTrackId = null;
      this.unsubI18n = null;
    }

    mount(containerEl, hooks = {}) {
      this.container = containerEl;
      if (hooks && Object.keys(hooks).length) {
        this.hooks = { ...this.hooks, ...hooks };
      }
      if (!this.unsubI18n && RYTM.i18n && typeof RYTM.i18n.onChange === "function") {
        this.unsubI18n = RYTM.i18n.onChange(() => {
          if (this.container && this.container.classList.contains("active")) {
            this.render();
          }
        });
      }
      return this.load();
    }

    setPlayingTrackId(id) {
      this.playingTrackId = id || null;
      if (!this.container) return;
      this.container.querySelectorAll("[data-disc-track-id]").forEach((row) => {
        row.classList.toggle("playing", row.dataset.discTrackId === this.playingTrackId);
      });
    }

    isActive() {
      return Boolean(this.container?.classList.contains("active"));
    }

    visibleEntries() {
      return (this.feed.tracks || []).filter((entry) => !RYTM.app?.isRecommendationHidden?.((entry?.track || entry)?.id));
    }

    refreshHidden() {
      if (this.isActive()) this.render();
    }

    // Tracks shown again: cached feeds may have been filtered by the server while they were hidden.
    restoreTracks(ids) {
      const includesAll = (feed) => {
        const shown = new Set(feed.tracks.map((entry) => (entry?.track || entry)?.id));
        return ids.every((id) => shown.has(id));
      };
      for (const hit of this.feedCache.values()) {
        if (!includesAll(hit.feed)) hit.at = -Infinity;
      }
      if (!this.loading && includesAll(this.feed)) return;
      if (this.isActive()) {
        this.load({ force: true });
      } else if (this.loading) {
        this.loadSeq++;
        this.abortController?.abort();
        this.abortController = null;
        this.loading = false;
      }
    }

    async refresh() {
      this.reroll += 1;
      // Manual refresh always bypasses the cache (that is its whole purpose).
      return this.load({ force: true });
    }

    async load({ force = false } = {}) {
      if (!this.container) return;
      if (this.abortController) {
        try { this.abortController.abort(); } catch (_) {}
        this.abortController = null;
      }
      const seq = ++this.loadSeq;
      const cacheKey = `${this.mode}:${this.mood}`;
      const hit = this.feedCache.get(cacheKey);
      if (!force) {
        if (hit && Date.now() - hit.at < 60_000) {
          this.feed = hit.feed;
          this.extraMixes = hit.extraMixes;
          this.lastError = null;
          this.loading = false;
          this.render();
          return;
        }
      }
      if (hit) {
        this.feed = hit.feed;
        this.extraMixes = hit.extraMixes;
      } else {
        this.feed = { tracks: [], mixes: [] };
        this.extraMixes = [];
      }
      const controller = typeof AbortController === "function" ? new AbortController() : null;
      this.abortController = controller;
      this.loading = true;
      this.lastError = null;
      this.render();

      const newArtistsOnly = this.mode === "new_artists";
      const moodParam = this.mood === "all" ? null : this.mood;
      const reqOpts = controller ? { signal: controller.signal } : undefined;

      try {
        const [feedResult, mixesResult] = await Promise.allSettled([
          RYTM.api && typeof RYTM.api.getMusicDiscover === "function"
            ? RYTM.api.getMusicDiscover({
                mode: this.mode,
                mood: moodParam,
                new_artists_only: newArtistsOnly,
                reroll: this.reroll
              }, reqOpts)
            : Promise.resolve(null),
          RYTM.api && typeof RYTM.api.getMusicMixes === "function"
            ? RYTM.api.getMusicMixes({ mood: moodParam }, reqOpts)
            : Promise.resolve(null)
        ]);

        if (seq !== this.loadSeq || (controller && controller.signal.aborted)) return;

        const feedRes = feedResult.value;
        const mixesRes = mixesResult.value;
        if (feedResult.status === "rejected" || mixesResult.status === "rejected") {
          console.warn("Discover could not refresh", feedResult.reason ?? mixesResult.reason);
          this.lastError = t("discover_load_error", null, "Discover could not be refreshed.", "ディスカバーを更新できませんでした。");
        }
        const feed = feedRes || hit?.feed || {
          mode: this.mode,
          mood: moodParam,
          excluded_known_count: 0,
          tracks: [],
          mixes: []
        };
        const fetchedMixes = Array.isArray(mixesRes)
          ? mixesRes
          : (mixesRes && Array.isArray(mixesRes.mixes) ? mixesRes.mixes : (hit?.extraMixes || []));

        this.feed = {
          mode: feed.mode || this.mode,
          mood: feed.mood ?? moodParam,
          excluded_known_count: Number(feed.excluded_known_count) || 0,
          tracks: Array.isArray(feed.tracks) ? feed.tracks : [],
          mixes: Array.isArray(feed.mixes) ? feed.mixes : []
        };
        this.extraMixes = fetchedMixes;

        if (!this.lastError && feedRes) {
          if (this.feedCache.size >= 32) {
            const oldestKey = this.feedCache.keys().next().value;
            if (oldestKey !== undefined) this.feedCache.delete(oldestKey);
          }
          this.feedCache.set(cacheKey, {
            at: Date.now(),
            feed: this.feed,
            extraMixes: this.extraMixes
          });
        }
      } catch (err) {
        if (seq !== this.loadSeq || (err && err.name === "AbortError") || (controller && controller.signal.aborted)) {
          return;
        }
        console.warn("Discover could not refresh", err);
        this.lastError = t("discover_load_error", null, "Discover could not be refreshed.", "ディスカバーを更新できませんでした。");
      } finally {
        if (this.abortController === controller) {
          this.abortController = null;
        }
        if (seq === this.loadSeq) {
          this.loading = false;
          this.render();
        }
      }
    }

    getMergedMixes() {
      const seen = new Set();
      const out = [];
      for (const m of [...(this.feed.mixes || []), ...(this.extraMixes || [])]) {
        if (!m || !m.id || seen.has(m.id)) continue;
        seen.add(m.id);
        out.push(m);
      }
      return out;
    }

    async playTrack(track) {
      if (!track) return;
      try {
        if (typeof this.hooks.playTrack === "function") {
          await this.hooks.playTrack(track);
          return;
        }
        const snap = await RYTM.api.play({ track, axis: "music" });
        if (snap && typeof this.hooks.onSnapshot === "function") {
          this.hooks.onSnapshot(snap);
        }
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      }
    }

    async queueTrack(track) {
      if (!track) return;
      try {
        if (typeof this.hooks.queueTrack === "function") {
          await this.hooks.queueTrack(track);
          return;
        }
        const nextQueue = await RYTM.api.updateQueue({ tracks: [track] });
        if (nextQueue && typeof this.hooks.onQueue === "function") {
          this.hooks.onQueue(nextQueue);
        }
        this.hooks.toast?.("info", `${t("queue_added_toast", null, "Added to queue", "キューに追加しました")} · ${track.title}`);
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      }
    }

    async toggleLikeTrack(track) {
      if (!track || !track.id) return;
      try {
        if (typeof this.hooks.toggleLike === "function") {
          await this.hooks.toggleLike(track);
          return;
        }
        if (RYTM.app && typeof RYTM.app.toggleLikeTrack === "function") {
          await RYTM.app.toggleLikeTrack(track);
          return;
        }
        await RYTM.api.toggleLike(track);
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      }
    }

    async startRadio(track) {
      if (!track) return;
      try {
        if (typeof this.hooks.startRadio === "function") {
          await this.hooks.startRadio(track);
          return;
        }
        const res = await RYTM.api.getMusicRadio(track.id);
        const tracks = [track, ...(res.tracks || []).filter((tr) => tr.id !== track.id)];
        await RYTM.api.updateQueue({ tracks, play_now: true, autoplay_radio: true });
        const snap = await RYTM.api.getPlayerState();
        if (snap && typeof this.hooks.onSnapshot === "function") {
          this.hooks.onSnapshot(snap);
        }
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      }
    }

    async diveIntoUnknown() {
      const tracks = this.visibleEntries().map((d) => d.track).filter(Boolean);
      if (!tracks.length) return;
      try {
        if (typeof this.hooks.playTracks === "function") {
          await this.hooks.playTracks(tracks);
          return;
        }
        await RYTM.api.updateQueue({ tracks, play_now: true, autoplay_radio: true });
        const snap = await RYTM.api.getPlayerState();
        if (snap && typeof this.hooks.onSnapshot === "function") {
          this.hooks.onSnapshot(snap);
        }
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      }
    }

    async resolveMixTracks(mix) {
      if (!mix) return [];
      if (Array.isArray(mix.tracks) && mix.tracks.length) return mix.tracks;
      const pl = await RYTM.api.getMusicPlaylist(mix.id);
      const tracks = (pl && Array.isArray(pl.tracks)) ? pl.tracks : [];
      if (tracks.length) mix.tracks = tracks;
      return tracks;
    }

    async playMix(mix) {
      try {
        const tracks = await this.resolveMixTracks(mix);
        if (!tracks.length) {
          this.hooks.toast?.("warn", t("discover_mix_empty", null, "This mix has no available tracks.", "このミックスには再生できる曲がありません。"));
          return;
        }
        if (typeof this.hooks.playTracks === "function") {
          await this.hooks.playTracks(tracks);
          return;
        }
        await RYTM.api.updateQueue({ tracks, play_now: true });
        const snap = await RYTM.api.getPlayerState();
        if (snap && typeof this.hooks.onSnapshot === "function") {
          this.hooks.onSnapshot(snap);
        }
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      }
    }

    async openMix(mix) {
      if (!mix) return;
      try {
        await this.resolveMixTracks(mix);
        this.activeMix = mix;
        this.render();
      } catch (err) {
        this.hooks.toast?.("error", err?.message || t("discover_mix_error", null, "Could not load this mix.", "ミックスを読み込めませんでした。"));
      }
    }

    renderTrackRow(entry, { hideable = false } = {}) {
      const tr = entry && entry.track ? entry.track : entry;
      if (!tr) return "";
      const isNow = this.playingTrackId === tr.id;
      const liked = Boolean(tr.is_liked || RYTM.app?.isTrackLiked?.(tr.id));
      const reason = entry.reason || "";
      const seed = entry.seed_label ? ` · ${entry.seed_label}` : "";
      const durText = Number(tr.duration_ms) >= 1000 ? fmtTime(tr.duration_ms) : "—";
      return `
        <div class="quick-row discover-track-row ${isNow ? "playing" : ""}" data-disc-track-id="${escapeAttr(tr.id)}">
          <img class="quick-row-thumb" src="${escapeAttr(tr.thumbnail_url || "")}" alt="">
          <div class="discover-track-meta">
            <div class="truncate" style="font-size:13px;font-weight:600">${escapeHtml(tr.title)}</div>
            <div class="discover-track-sub">
              <span class="truncate">${escapeHtml(tr.artist)}${tr.album ? ` · ${escapeHtml(tr.album)}` : ""}</span>
              ${entry.is_new_artist ? `<span class="discover-badge-new">${escapeHtml(t("discover_new_artist", null, "New Artist"))}</span>` : ""}
              ${reason ? `<span class="discover-reason truncate">${escapeHtml(reason + seed)}</span>` : ""}
            </div>
          </div>
          <div class="discover-track-actions">
            <button class="icon-btn-sm row-like-btn ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(t("common_like", null, "Like", "高評価"))}" aria-label="${escapeAttr(t("common_like", null, "Like", "高評価"))}" aria-pressed="${liked ? "true" : "false"}" style="${liked ? "color:var(--danger)" : ""}">${RYTM.rowIcons.like}</button>
            <button class="btn btn-sm" data-disc-queue="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(t("add_to_queue", null, "Queue"))}">${RYTM.rowIcons.add}</button>
            <button class="btn btn-sm" data-disc-radio="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(t("start_radio", null, "Smart Radio"))}">${escapeHtml(t("start_radio", null, "Radio"))}</button>
            ${hideable ? RYTM.app?.hideRecommendationButton?.(tr) || "" : ""}
            <button class="tb-icon-btn" data-track-more type="button" aria-haspopup="menu" aria-expanded="false" aria-label="${escapeAttr(t("common_more_actions", null, "More actions", "その他の操作"))}">${RYTM.rowIcons.more}</button>
            <span class="mono" style="font-size:11px;color:var(--text-muted);min-width:36px;text-align:right">${durText}</span>
          </div>
        </div>
      `;
    }

    renderMixCard(mix) {
      const pct = typeof mix.unheard_ratio === "number" ? Math.round(mix.unheard_ratio * 100) : null;
      return `
        <div class="media-card" data-disc-mix-open="${escapeAttr(mix.id)}" tabindex="0" role="button">
          <div class="media-thumb-wrap">
            <img class="media-thumb" src="${escapeAttr(mix.thumbnail_url || "")}" alt="">
            ${pct !== null ? `<span class="discover-mix-badge">${escapeHtml(t("discover_unheard_pct", { pct }, `${pct}% Unheard`))}</span>` : ""}
            <button class="thumb-play-fab" data-disc-mix-play="${escapeAttr(mix.id)}" type="button" title="${escapeAttr(t("discover_play_mix", null, "Play Mix"))}">▶</button>
          </div>
          <div class="media-title truncate">${escapeHtml(mix.title)}</div>
          <div class="media-sub truncate">${escapeHtml(mix.subtitle || "")}</div>
        </div>
      `;
    }

    render() {
      if (!this.container) return;

      const mixes = this.getMergedMixes();
      const tracks = this.visibleEntries();
      const allHidden = !tracks.length && (this.feed.tracks || []).length > 0;
      const excludedCount = this.feed.excluded_known_count || 0;

      if (this.activeMix) {
        const mix = this.activeMix;
        const mixTracks = mix.tracks || [];
        const pct = typeof mix.unheard_ratio === "number" ? Math.round(mix.unheard_ratio * 100) : null;
        this.container.innerHTML = `
          <div class="discover-shell">
            <div class="discover-mix-detail">
              <div>
                <button class="btn btn-sm" id="discoverMixBackBtn" type="button">← ${escapeHtml(t("discover_back_mixes", null, "All Mixes"))}</button>
              </div>
              <div class="cloud-playlist-hero">
                <img src="${escapeAttr(mix.thumbnail_url || "")}" alt="">
                <div style="min-width:0;flex:1">
                  <div class="hero-kicker">${escapeHtml(t("discover_popular_mixes", null, "Popular Mixes"))}</div>
                  <h2 class="truncate" style="font-size:19px;font-weight:700;margin:2px 0">${escapeHtml(mix.title)}</h2>
                  <div class="section-sub truncate">${escapeHtml(mix.subtitle || "")}${pct !== null ? ` · ${escapeHtml(t("discover_unheard_pct", { pct }, `${pct}% Unheard`))}` : ""}</div>
                  <div style="margin-top:10px">
                    <button class="btn btn-accent btn-sm" id="discoverMixPlayAllBtn" type="button">${escapeHtml(t("discover_play_mix", null, "Play Mix"))}</button>
                  </div>
                </div>
              </div>
              <div class="discover-track-list">
                ${mixTracks.map((tr) => this.renderTrackRow({ track: tr, is_new_artist: false, reason: "" })).join("")}
              </div>
            </div>
          </div>
        `;
        this.bindMixDetailEvents(mixTracks);
        return;
      }

      this.container.innerHTML = `
        <div class="discover-shell">
          <div class="discover-header">
            <div style="min-width:0">
              <h2 class="section-title">${escapeHtml(t("discover_title", null, "Discovery Lab"))}</h2>
              <div class="section-sub">${escapeHtml(t("discover_subtitle", null, "Explore unheard tracks, new artists & curated mixes outside your repeat loop."))}</div>
            </div>
            <div class="discover-controls">
              <span class="discover-stats-pill">${escapeHtml(t("discover_excluded_count", { count: excludedCount }, `${excludedCount} known filtered`))}</span>
              <button class="btn btn-sm" id="discoverRerollBtn" type="button" ${this.loading ? "disabled" : ""}>${escapeHtml(t("discover_reroll", null, "Reroll"))}</button>
              <button class="btn btn-accent btn-sm" id="discoverDiveBtn" type="button" ${!tracks.length ? "disabled" : ""}>${escapeHtml(t("discover_dive", null, "Dive Into Unknown"))}</button>
            </div>
          </div>

          <div class="section-bar" style="gap:10px">
            <div class="discover-modes" role="tablist" aria-label="Discovery Mode">
              ${MODES.map((m) => `
                <button class="discover-mode-btn ${this.mode === m.id ? "active" : ""}" data-disc-mode="${m.id}" type="button" role="tab" aria-selected="${this.mode === m.id}">
                  ${escapeHtml(t(m.key, null, m.fallback))}
                </button>
              `).join("")}
            </div>
            <div class="discover-moods" role="tablist" aria-label="Discovery Mood">
              ${MOODS.map((m) => `
                <button class="chip ${this.mood === m.id ? "active" : ""}" data-disc-mood="${m.id}" type="button" role="tab" aria-selected="${this.mood === m.id}">
                  ${escapeHtml(t(m.key, null, m.fallback))}
                </button>
              `).join("")}
            </div>
          </div>

          ${this.lastError ? `<div class="inline-error-banner" role="alert">
            <span>${escapeHtml(this.lastError)}</span>
            <button class="btn btn-sm inline-retry-btn" id="discoverRetryBtn" type="button">${escapeHtml(t("common_retry", null, "Retry", "再試行"))}</button>
          </div>` : ""}
          <div>
            <div class="section-bar" style="margin-bottom:8px">
              <h3 style="font-size:14.5px;font-weight:650">${escapeHtml(t("discover_unheard_tracks", null, "Unheard Tracks"))}</h3>
              <span class="mono section-sub" style="font-size:11px">${tracks.length}</span>
            </div>
            ${tracks.length ? `
              <div class="discover-track-list">
                ${tracks.map((entry) => this.renderTrackRow(entry, { hideable: true })).join("")}
              </div>
            ` : (allHidden ? `
              <div class="control-card">
                <span class="section-sub">${escapeHtml(t("rec_all_hidden"))}</span>
                <div class="chip-row">
                  <button class="btn btn-sm" data-rec-manage type="button">${escapeHtml(t("rec_manage"))}</button>
                </div>
              </div>
            ` : (this.lastError ? "" : `
              <div class="control-card">
                <span class="section-sub">${escapeHtml(this.loading ? t("cloud.loading", null, "Loading…", "読み込み中…") : t("discover_empty", null, "No unheard tracks matched this mood.", "このムードに一致する未聴の曲がありません。"))}</span>
              </div>
            `))}
          </div>

          ${mixes.length ? `
            <div>
              <div class="section-bar" style="margin-bottom:10px">
                <h3 style="font-size:14.5px;font-weight:650">${escapeHtml(t("discover_popular_mixes", null, "Popular Mixes"))}</h3>
              </div>
              <div class="discover-mix-grid">
                ${mixes.map((mix) => this.renderMixCard(mix)).join("")}
              </div>
            </div>
          ` : ""}
        </div>
      `;

      this.bindEvents(tracks.map((d) => d.track).filter(Boolean), mixes);
    }

    bindTrackActions(trackList) {
      const map = new Map(trackList.map((tr) => [tr.id, tr]));
      this.container.querySelectorAll("[data-disc-track-id]").forEach((row) => {
        row.querySelector("[data-track-more]")?.addEventListener("click", (e) => {
          e.stopPropagation();
          RYTM.app?.openTrackMenu?.(e.currentTarget, map.get(row.dataset.discTrackId));
        });
        row.addEventListener("click", (e) => {
          if (e.target.closest("button")) return;
          const tr = map.get(row.dataset.discTrackId);
          if (tr) this.playTrack(tr);
        });
      });
      this.container.querySelectorAll("[data-row-like]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          const tr = map.get(btn.dataset.rowLike);
          if (tr) this.toggleLikeTrack(tr);
        });
      });
      this.container.querySelectorAll("[data-rec-hide]").forEach((btn) => {
        btn.addEventListener("click", (e) => RYTM.app?.onHideRecommendationClick?.(e, map.get(btn.dataset.recHide)));
      });
      this.container.querySelectorAll("[data-disc-queue]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          const tr = map.get(btn.dataset.discQueue);
          if (tr) this.queueTrack(tr);
        });
      });
      this.container.querySelectorAll("[data-disc-radio]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          const tr = map.get(btn.dataset.discRadio);
          if (tr) this.startRadio(tr);
        });
      });
    }

    bindMixDetailEvents(mixTracks) {
      this.container.querySelector("#discoverMixBackBtn")?.addEventListener("click", () => {
        this.activeMix = null;
        this.render();
      });
      this.container.querySelector("#discoverMixPlayAllBtn")?.addEventListener("click", () => {
        if (this.activeMix) this.playMix(this.activeMix);
      });
      this.bindTrackActions(mixTracks);
    }

    bindEvents(tracks, mixes) {
      this.container.querySelector("#discoverRetryBtn")?.addEventListener("click", () => this.load({ force: true }));
      this.container.querySelector("#discoverRerollBtn")?.addEventListener("click", () => {
        this.refresh();
      });
      this.container.querySelector("#discoverDiveBtn")?.addEventListener("click", () => {
        this.diveIntoUnknown();
      });
      this.container.querySelectorAll("[data-rec-manage]").forEach((btn) => {
        btn.addEventListener("click", () => RYTM.app?.openSettingsModal?.({ focusHidden: true }));
      });

      this.container.querySelectorAll("[data-disc-mode]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const next = btn.dataset.discMode;
          if (next === this.mode) return;
          this.mode = next;
          this.load();
        });
      });

      this.container.querySelectorAll("[data-disc-mood]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const next = btn.dataset.discMood;
          if (next === this.mood) return;
          this.mood = next;
          this.load();
        });
      });

      this.bindTrackActions(tracks);

      const mixMap = new Map(mixes.map((m) => [m.id, m]));
      this.container.querySelectorAll("[data-disc-mix-play]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          const mix = mixMap.get(btn.dataset.discMixPlay);
          if (mix) this.playMix(mix);
        });
      });
      this.container.querySelectorAll("[data-disc-mix-open]").forEach((card) => {
        card.addEventListener("click", () => {
          const mix = mixMap.get(card.dataset.discMixOpen);
          if (mix) this.openMix(mix);
        });
        card.addEventListener("keydown", (e) => {
          if (e.target.closest("[data-disc-mix-play]")) return;
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            const mix = mixMap.get(card.dataset.discMixOpen);
            if (mix) this.openMix(mix);
          }
        });
      });
    }
  }

  RYTM.discoverView = new DiscoveryLabView();
})();
