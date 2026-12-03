(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const RATES = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0];

  class YouTubeCinemaAxis {
    constructor() {
      this.root = null;
      this.activeTab = "cinema";
      this.drawerOpen = true;
      this.drawerMode = "related";
      this.hideShorts = true;
      this.currentVideo = null;
      this.loadingVideoId = null;
      this.related = [];
      this.searchResults = [];
      this.subscriptions = [];
      this.subFeed = [];
      this.watchLater = [];
      this.sponsorSegments = [];
      this.skippedUuids = new Set();
      this.abLoop = null;
      this.pendingA = null;
      this.playbackRate = 1.0;
      this.previewPosMs = 0;
      this.previewPlaying = false;
      this.previewTick = null;
      this.glowRaf = null;
      this.lastGlowAt = 0;
      this.sampleCanvas = document.createElement("canvas");
      this.sampleCanvas.width = 24;
      this.sampleCanvas.height = 14;
      this.hooks = {};
    }

    mount(root, hooks = {}) {
      this.root = root;
      this.hooks = hooks;
      this.renderShell();
    }

    setConfig(cfg) {
      if (cfg && typeof cfg.hide_shorts === "boolean") {
        this.hideShorts = cfg.hide_shorts;
      }
      this.sponsorCategories = new Set(
        (cfg && Array.isArray(cfg.sponsorblock_video_categories))
          ? cfg.sponsorblock_video_categories
          : ["sponsor", "selfpromo", "interaction", "intro", "outro"]
      );
    }

    setTab(tab) {
      this.activeTab = tab;
      document.querySelectorAll("#youtubeNav [data-yt-tab]").forEach((btn) => {
        btn.classList.toggle("active", btn.dataset.ytTab === tab);
      });
      this.renderActiveTab();
      if (tab === "subscriptions") this.loadSubscriptions();
      if (tab === "watch-later") this.loadWatchLater();
    }

    async activate(initialVideoId, startPositionMs = null, { notifyBackend = true } = {}) {
      if (!this.root) return;
      if (!this.root.querySelector(".yt-axis")) {
        this.renderShell();
      }
      await Promise.all([this.loadSubscriptions(), this.loadWatchLater()]);
      if (initialVideoId) {
        if (this.loadingVideoId === initialVideoId) {
          this.startGlowLoop();
          return;
        }
        if (this.currentVideo && this.currentVideo.id === initialVideoId) {
          if (this.activeTab !== "cinema") {
            this.activeTab = "cinema";
            this.renderActiveTab();
            this.bindVideoStream(startPositionMs);
          } else if (typeof startPositionMs === "number") {
            this.seekToMs(startPositionMs);
          }
        } else {
          await this.loadVideoById(initialVideoId, startPositionMs, { notifyBackend });
        }
      } else if (!this.currentVideo) {
        const res = await RYTM.api.searchYoutube("ambient acoustic live", this.hideShorts).catch(() => ({ items: [] }));
        this.searchResults = res.items || [];
        if (this.searchResults.length) {
          await this.loadVideoById(this.searchResults[0].id, startPositionMs, { notifyBackend });
        }
      } else if (typeof startPositionMs === "number") {
        this.seekToMs(startPositionMs);
      }
      this.startGlowLoop();
    }

    deactivate() {
      const videoEl = this.root?.querySelector("#ytVideoEl");
      if (videoEl && !videoEl.paused) videoEl.pause();
      this.previewPlaying = false;
      clearInterval(this.previewTick);
      cancelAnimationFrame(this.glowRaf);
      this.glowRaf = null;
    }

    getCurrentPositionMs() {
      const videoEl = this.root?.querySelector("#ytVideoEl");
      if (videoEl && !RYTM.api.previewMode && Number.isFinite(videoEl.currentTime)) {
        return Math.floor(videoEl.currentTime * 1000);
      }
      return Math.floor(this.previewPosMs);
    }

    async loadVideoById(id, startPositionMs = null, { notifyBackend = true } = {}) {
      this.loadingVideoId = id;
      this.skippedUuids.clear();
      this.pendingA = null;
      this.abLoop = null;
      try {
        const details = await RYTM.api.getYoutubeVideo(id);
        this.currentVideo = details.video;
        this.related = details.related || [];
      } catch (err) {
        this.loadingVideoId = null;
        this.hooks.toast && this.hooks.toast("error", err.message || "Failed to load video");
        return;
      }

      if (notifyBackend && this.currentVideo) {
        RYTM.api.play({
          video: this.currentVideo,
          axis: "youtube",
          position_ms: typeof startPositionMs === "number" ? Math.max(0, Math.round(startPositionMs)) : 0
        }).catch(() => {});
      }

      try {
        const sb = await RYTM.api.getSponsorBlock(id, "youtube");
        this.sponsorSegments = (sb && sb.segments) || [];
      } catch (_) {
        this.sponsorSegments = [];
      } finally {
        this.loadingVideoId = null;
      }

      this.activeTab = "cinema";
      this.renderActiveTab();
      this.bindVideoStream(startPositionMs);
    }

    bindVideoStream(startPositionMs) {
      const videoEl = this.root?.querySelector("#ytVideoEl");
      const previewPoster = this.root?.querySelector("#ytPreviewPoster");
      if (!videoEl || !this.currentVideo) return;

      clearInterval(this.previewTick);
      this.previewPosMs = typeof startPositionMs === "number" ? startPositionMs : 0;

      if (RYTM.api.previewMode) {
        videoEl.removeAttribute("src");
        if (previewPoster) previewPoster.classList.remove("hidden");
        this.previewPlaying = true;
        this.previewTick = setInterval(() => {
          if (!this.previewPlaying || !this.currentVideo) return;
          this.previewPosMs += Math.round(120 * this.playbackRate);
          const dur = this.currentVideo.duration_ms || 258000;
          if (this.abLoop && this.previewPosMs >= this.abLoop[1]) {
            this.previewPosMs = this.abLoop[0];
          } else if (this.previewPosMs >= dur) {
            this.previewPosMs = 0;
          }
          this.checkSponsorBlock(this.previewPosMs);
          this.updateTimelineHud();
        }, 120);
        this.updateTimelineHud();
        return;
      }

      if (previewPoster) previewPoster.classList.add("hidden");
      videoEl.onerror = () => {
        this.hooks.toast && this.hooks.toast("error", "Video stream failed to load.");
      };
      videoEl.src = RYTM.api.videoStreamUrl(this.currentVideo.id);
      videoEl.playbackRate = this.playbackRate;
      videoEl.addEventListener("loadedmetadata", () => {
        if (typeof startPositionMs === "number" && startPositionMs > 0) {
          videoEl.currentTime = startPositionMs / 1000;
        }
        videoEl.play().catch(() => {});
      }, { once: true });
    }

    seekToMs(ms) {
      const dur = this.currentVideo?.duration_ms || 1;
      const clamped = Math.max(0, Math.min(dur, ms));
      const videoEl = this.root?.querySelector("#ytVideoEl");
      if (videoEl && !RYTM.api.previewMode && Number.isFinite(videoEl.duration)) {
        videoEl.currentTime = clamped / 1000;
      }
      this.previewPosMs = clamped;
      this.updateTimelineHud();
    }

    checkSponsorBlock(posMs) {
      for (const seg of this.sponsorSegments) {
        if (this.skippedUuids.has(seg.uuid)) continue;
        if (this.sponsorCategories && !this.sponsorCategories.has(seg.category)) continue;
        if (posMs >= seg.start_ms && posMs < seg.end_ms - 400) {
          this.skippedUuids.add(seg.uuid);
          const savedSec = Math.max(1, Math.round((seg.end_ms - posMs) / 1000));
          this.seekToMs(seg.end_ms);
          const msg = RYTM.i18n.t("sponsor_skipped", { cat: seg.category, sec: savedSec });
          this.hooks.toast && this.hooks.toast("sponsor", msg);
          break;
        }
      }
    }

    async triggerHandoffToMusic() {
      if (!this.currentVideo) return;
      const posMs = this.getCurrentPositionMs();
      this.deactivate();
      if (typeof this.hooks.onHandoffToMusic === "function") {
        await this.hooks.onHandoffToMusic(this.currentVideo.id, posMs);
      }
    }

    renderShell() {
      if (!this.root) return;
      const t = RYTM.i18n.t;
      this.root.innerHTML = `
        <div class="yt-axis">
          <div class="yt-topbar">
            <form class="yt-search-form" id="ytSearchForm">
              <input class="text-input" id="ytSearchInput" type="text" placeholder="${escapeAttr(t("yt_search_placeholder"))}">
              <button class="btn btn-accent btn-sm" type="submit">Search</button>
            </form>
            <label style="display:flex;align-items:center;gap:7px;font-size:12px;color:var(--text-secondary)">
              <span>${t("yt_hide_shorts")}</span>
              <button class="switch ${this.hideShorts ? "on" : ""}" id="ytHideShortsBtn" type="button"></button>
            </label>
            <div class="chip-row">
              <button class="chip ${this.activeTab === "cinema" ? "active" : ""}" data-yt-sub="cinema" type="button">${t("yt_cinema")}</button>
              <button class="chip ${this.activeTab === "subscriptions" ? "active" : ""}" data-yt-sub="subscriptions" type="button">${t("yt_subs")}</button>
              <button class="chip ${this.activeTab === "watch-later" ? "active" : ""}" data-yt-sub="watch-later" type="button">${t("yt_watch_later")}</button>
            </div>
          </div>
          <div id="ytBodyMount"></div>
        </div>
      `;

      this.root.querySelector("#ytSearchForm").addEventListener("submit", async (e) => {
        e.preventDefault();
        const q = this.root.querySelector("#ytSearchInput").value.trim();
        if (!q) return;
        const res = await RYTM.api.searchYoutube(q, this.hideShorts).catch(() => ({ items: [] }));
        this.searchResults = res.items || [];
        this.activeTab = "search";
        this.renderActiveTab();
      });

      this.root.querySelector("#ytHideShortsBtn").addEventListener("click", (e) => {
        this.hideShorts = !this.hideShorts;
        e.currentTarget.classList.toggle("on", this.hideShorts);
        if (this.hooks.onHideShortsChange) this.hooks.onHideShortsChange(this.hideShorts);
      });

      this.root.querySelectorAll("[data-yt-sub]").forEach((btn) => {
        btn.addEventListener("click", () => this.setTab(btn.dataset.ytSub));
      });

      this.renderActiveTab();
    }

    renderActiveTab() {
      const mount = this.root?.querySelector("#ytBodyMount");
      if (!mount) return;
      this.root.querySelectorAll("[data-yt-sub]").forEach((b) => {
        b.classList.toggle("active", b.dataset.ytSub === this.activeTab);
      });

      if (this.activeTab === "subscriptions") {
        this.renderSubscriptionsTab(mount);
        return;
      }
      if (this.activeTab === "watch-later") {
        this.renderWatchLaterTab(mount);
        return;
      }
      if (this.activeTab === "search") {
        this.renderSearchTab(mount);
        return;
      }
      this.renderCinemaTab(mount);
    }

    renderCinemaTab(mount) {
      const t = RYTM.i18n.t;
      const v = this.currentVideo;
      if (!v) {
        mount.innerHTML = `<div class="section-sub" style="padding:30px">Search any YouTube video above to launch RustYoutube Cinema.</div>`;
        return;
      }
      const isSub = this.subscriptions.some((s) => s.channel_id === v.channel_id);
      const isSaved = this.watchLater.some((w) => w.id === v.id);
      const chapters = Array.isArray(v.chapters) ? v.chapters : [];

      mount.innerHTML = `
        <div class="yt-cinema-grid ${this.drawerOpen ? "" : "drawer-collapsed"}">
          <div class="yt-stage-card">
            <canvas class="yt-glow-canvas" id="ytGlowCanvas" width="320" height="180"></canvas>
            <div class="yt-player-frame">
              <video class="yt-video" id="ytVideoEl" playsinline preload="metadata"></video>
              <div class="yt-preview-poster hidden" id="ytPreviewPoster">
                <img src="${escapeAttr(v.thumbnail_url)}" alt="" style="width:160px;border-radius:12px;border:1px solid var(--border-strong)">
                <div style="font-weight:650;font-size:15px">${escapeHtml(v.title)}</div>
                <div class="mono" style="font-size:11px;color:var(--accent-secondary)">STANDALONE CINEMA PREVIEW · LIVE STREAM WIRED TO /api/stream/video/${escapeHtml(v.id)}</div>
              </div>
            </div>

            <div class="yt-hud">
              <div class="yt-scrubber" id="ytScrubber">
                <div class="yt-scrub-buf" id="ytScrubBuf" style="width:100%"></div>
                <div class="yt-scrub-fill" id="ytScrubFill" style="width:0%"></div>
                <div id="ytScrubMarkers"></div>
              </div>

              <div class="yt-controls-bar">
                <div class="yt-controls-group">
                  <button class="btn btn-sm btn-accent" id="ytPlayPauseBtn" type="button">❚❚</button>
                  <span class="mono" id="ytTimeDisplay" style="font-size:11.5px;color:var(--text-secondary)">0:00 / ${fmtTime(v.duration_ms)}</span>
                  <select class="tb-pill-btn" id="ytRateSelect" aria-label="Playback Rate" style="cursor:pointer">
                    ${RATES.map((r) => `<option value="${r}" ${r === this.playbackRate ? "selected" : ""}>${r.toFixed(2).replace(/\.00$/, "")}×</option>`).join("")}
                  </select>
                  <button class="btn btn-sm" id="ytAbBtn" type="button">${this.abLoop ? t("yt_ab_clear") : (this.pendingA !== null ? t("yt_ab_set_b") : t("yt_ab_set_a"))}</button>
                </div>

                <div class="yt-controls-group">
                  <button class="handoff-cta" id="ytHandoffBtn" type="button" title="Seamless Audio Handoff (M)">
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>
                    <span>${t("yt_handoff_music")}</span>
                    <span class="mono" id="ytHandoffStamp" style="opacity:0.85">0:00</span>
                  </button>
                  <button class="btn btn-sm" id="ytDrawerToggleBtn" type="button">${t("yt_toggle_drawer")}</button>
                </div>
              </div>

              ${chapters.length ? `
                <div class="chapter-rail" id="ytChapterRail">
                  ${chapters.map((ch, idx) => `
                    <button class="chapter-pill" data-ch-idx="${idx}" data-ch-ms="${ch.start_ms}" type="button">
                      <span class="mono" style="color:var(--accent-luminous)">${fmtTime(ch.start_ms)}</span>
                      <span>${escapeHtml(ch.title)}</span>
                    </button>
                  `).join("")}
                </div>
              ` : ""}

              <div class="section-bar" style="padding-top:6px;border-top:1px solid var(--border-hairline)">
                <div style="min-width:0">
                  <div style="font-size:16px;font-weight:650">${escapeHtml(v.title)}</div>
                  <div class="section-sub">${escapeHtml(v.channel)} ${v.view_count_text ? `· ${escapeHtml(v.view_count_text)}` : ""} ${v.published_text ? `· ${escapeHtml(v.published_text)}` : ""}</div>
                </div>
                <div class="yt-controls-group">
                  <button class="btn btn-sm ${isSub ? "btn-accent" : ""}" id="ytSubBtn" type="button">${isSub ? t("yt_subscribed") : t("yt_subscribe")}</button>
                  <button class="btn btn-sm ${isSaved ? "btn-accent" : ""}" id="ytWatchLaterBtn" type="button">${isSaved ? t("yt_saved") : t("yt_save_later")}</button>
                </div>
              </div>
            </div>
          </div>

          <aside class="yt-drawer ${this.drawerOpen ? "" : "hidden"}" id="ytDrawerAside">
            <div class="chip-row">
              <button class="chip ${this.drawerMode === "related" ? "active" : ""}" data-drawer="related" type="button">${t("yt_related")}</button>
              <button class="chip ${this.drawerMode === "info" ? "active" : ""}" data-drawer="info" type="button">${t("yt_transcript")}</button>
            </div>
            <div id="ytDrawerBody"></div>
          </aside>
        </div>
      `;

      this.bindCinemaEvents();
      this.renderScrubMarkers();
      this.renderDrawerBody();
      this.updateTimelineHud();
    }

    bindCinemaEvents() {
      const v = this.currentVideo;
      const videoEl = this.root.querySelector("#ytVideoEl");
      const playBtn = this.root.querySelector("#ytPlayPauseBtn");

      if (videoEl) {
        videoEl.addEventListener("timeupdate", () => {
          const posMs = Math.floor(videoEl.currentTime * 1000);
          if (this.abLoop && posMs >= this.abLoop[1]) {
            videoEl.currentTime = this.abLoop[0] / 1000;
          }
          this.checkSponsorBlock(posMs);
          this.updateTimelineHud();
        });
        videoEl.addEventListener("play", () => { if (playBtn) playBtn.textContent = "❚❚"; });
        videoEl.addEventListener("pause", () => { if (playBtn) playBtn.textContent = "▶"; });
      }

      playBtn?.addEventListener("click", () => {
        if (RYTM.api.previewMode) {
          this.previewPlaying = !this.previewPlaying;
          playBtn.textContent = this.previewPlaying ? "❚❚" : "▶";
        } else if (videoEl) {
          if (videoEl.paused) videoEl.play().catch(() => {});
          else videoEl.pause();
        }
      });

      this.root.querySelector("#ytScrubber")?.addEventListener("click", (e) => {
        const rect = e.currentTarget.getBoundingClientRect();
        const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
        const dur = (!RYTM.api.previewMode && videoEl && Number.isFinite(videoEl.duration))
          ? videoEl.duration * 1000
          : (v.duration_ms || 1);
        this.seekToMs(ratio * dur);
      });

      this.root.querySelector("#ytRateSelect")?.addEventListener("change", (e) => {
        this.playbackRate = Number(e.target.value) || 1.0;
        if (videoEl) videoEl.playbackRate = this.playbackRate;
        RYTM.api.setVolume({ playback_rate: this.playbackRate }).catch(() => {});
      });

      this.root.querySelector("#ytAbBtn")?.addEventListener("click", async (e) => {
        const btn = e.currentTarget;
        const t = RYTM.i18n.t;
        const nowMs = this.getCurrentPositionMs();
        if (this.abLoop) {
          this.abLoop = null;
          this.pendingA = null;
          await RYTM.api.setAbLoop({ clear: true }).catch(() => {});
        } else if (this.pendingA === null) {
          this.pendingA = nowMs;
        } else {
          const a = Math.min(this.pendingA, nowMs);
          const b = Math.max(this.pendingA + 1000, nowMs);
          this.abLoop = [a, b];
          this.pendingA = null;
          await RYTM.api.setAbLoop({ a_ms: a, b_ms: b }).catch(() => {});
        }
        btn.textContent = this.abLoop ? t("yt_ab_clear") : (this.pendingA !== null ? t("yt_ab_set_b") : t("yt_ab_set_a"));
        this.renderScrubMarkers();
      });

      this.root.querySelector("#ytHandoffBtn")?.addEventListener("click", () => this.triggerHandoffToMusic());
      this.root.querySelector("#ytDrawerToggleBtn")?.addEventListener("click", () => {
        this.drawerOpen = !this.drawerOpen;
        this.root.querySelector(".yt-cinema-grid")?.classList.toggle("drawer-collapsed", !this.drawerOpen);
        this.root.querySelector("#ytDrawerAside")?.classList.toggle("hidden", !this.drawerOpen);
      });

      this.root.querySelectorAll("[data-ch-ms]").forEach((pill) => {
        pill.addEventListener("click", () => this.seekToMs(Number(pill.dataset.chMs) || 0));
      });

      this.root.querySelectorAll("[data-drawer]").forEach((btn) => {
        btn.addEventListener("click", () => {
          this.drawerMode = btn.dataset.drawer;
          this.root.querySelectorAll("[data-drawer]").forEach((b) => b.classList.toggle("active", b === btn));
          this.renderDrawerBody();
        });
      });

      this.root.querySelector("#ytSubBtn")?.addEventListener("click", async (e) => {
        const btn = e.currentTarget;
        const t = RYTM.i18n.t;
        const cid = v.channel_id || v.channel;
        const exists = this.subscriptions.some((s) => s.channel_id === cid);
        if (exists) {
          await RYTM.api.unsubscribeChannel(cid).catch(() => {});
        } else {
          await RYTM.api.subscribeChannel({ channel_id: cid, name: v.channel, avatar_url: v.channel_avatar || null }).catch(() => {});
        }
        await this.loadSubscriptions();
        const nowSub = this.subscriptions.some((s) => s.channel_id === cid);
        btn.classList.toggle("btn-accent", nowSub);
        btn.textContent = nowSub ? t("yt_subscribed") : t("yt_subscribe");
      });

      this.root.querySelector("#ytWatchLaterBtn")?.addEventListener("click", async (e) => {
        const btn = e.currentTarget;
        const t = RYTM.i18n.t;
        const exists = this.watchLater.some((w) => w.id === v.id);
        if (exists) await RYTM.api.removeWatchLater(v.id).catch(() => {});
        else await RYTM.api.addWatchLater(v).catch(() => {});
        await this.loadWatchLater();
        const nowSaved = this.watchLater.some((w) => w.id === v.id);
        btn.classList.toggle("btn-accent", nowSaved);
        btn.textContent = nowSaved ? t("yt_saved") : t("yt_save_later");
      });
    }

    renderScrubMarkers() {
      const container = this.root?.querySelector("#ytScrubMarkers");
      const v = this.currentVideo;
      if (!container || !v || !v.duration_ms) return;
      const dur = v.duration_ms;
      let html = "";
      this.sponsorSegments.forEach((seg) => {
        const left = (seg.start_ms / dur) * 100;
        const width = Math.max(0.6, ((seg.end_ms - seg.start_ms) / dur) * 100);
        html += `<span class="sb-seg" data-cat="${escapeAttr(seg.category)}" title="SponsorBlock: ${escapeAttr(seg.category)}" style="left:${left}%;width:${width}%"></span>`;
      });
      (v.chapters || []).forEach((ch) => {
        if (ch.start_ms > 0) {
          const left = (ch.start_ms / dur) * 100;
          html += `<span class="chapter-tick" style="left:${left}%"></span>`;
        }
      });
      if (this.abLoop) {
        const left = (this.abLoop[0] / dur) * 100;
        const width = Math.max(0.8, ((this.abLoop[1] - this.abLoop[0]) / dur) * 100);
        html += `<span class="ab-range" style="left:${left}%;width:${width}%"></span>`;
      }
      container.innerHTML = html;
    }

    renderDrawerBody() {
      const body = this.root?.querySelector("#ytDrawerBody");
      const v = this.currentVideo;
      if (!body || !v) return;
      if (this.drawerMode === "info") {
        body.innerHTML = `
          <div class="selectable" style="font-size:12.5px;color:var(--text-secondary);white-space:pre-wrap;line-height:1.65">${escapeHtml(v.description || "No description provided.")}</div>
          ${(v.chapters || []).length ? `
            <div style="margin-top:12px;display:flex;flex-direction:column;gap:5px">
              ${v.chapters.map((c) => `
                <button class="shortcut-row" data-jump-ms="${c.start_ms}" type="button">
                  <span class="truncate">${escapeHtml(c.title)}</span>
                  <span class="mono" style="color:var(--accent-luminous)">${fmtTime(c.start_ms)}</span>
                </button>
              `).join("")}
            </div>
          ` : ""}
        `;
        body.querySelectorAll("[data-jump-ms]").forEach((btn) => {
          btn.addEventListener("click", () => this.seekToMs(Number(btn.dataset.jumpMs) || 0));
        });
        return;
      }

      body.innerHTML = this.related.map((item) => `
        <div class="yt-related-item" data-rel-id="${escapeAttr(item.id)}">
          <img class="yt-related-thumb" src="${escapeAttr(item.thumbnail_url)}" alt="">
          <div style="min-width:0">
            <div style="font-size:12.5px;font-weight:600;line-height:1.3">${escapeHtml(item.title)}</div>
            <div class="section-sub truncate" style="margin-top:3px">${escapeHtml(item.channel)}</div>
            <div class="mono" style="font-size:10px;color:var(--text-muted);margin-top:2px">${fmtTime(item.duration_ms)}</div>
          </div>
        </div>
      `).join("");

      body.querySelectorAll("[data-rel-id]").forEach((el) => {
        el.addEventListener("click", () => this.loadVideoById(el.dataset.relId));
      });
    }

    renderSearchTab(mount) {
      mount.innerHTML = `
        <div class="card-grid">
          ${this.searchResults.map((v) => videoCardHtml(v)).join("")}
        </div>
      `;
      mount.querySelectorAll("[data-vid-id]").forEach((el) => {
        el.addEventListener("click", () => this.loadVideoById(el.dataset.vidId));
      });
    }

    renderSubscriptionsTab(mount) {
      const t = RYTM.i18n.t;
      mount.innerHTML = `
        <div style="display:flex;flex-direction:column;gap:14px">
          <div class="chip-row">
            ${this.subscriptions.length
              ? this.subscriptions.map((s) => `<span class="chip active">${escapeHtml(s.name)}</span>`).join("")
              : `<span class="section-sub">${t("yt_empty_subs")}</span>`}
          </div>
          <div class="card-grid">
            ${this.subFeed.map((v) => videoCardHtml(v)).join("")}
          </div>
        </div>
      `;
      mount.querySelectorAll("[data-vid-id]").forEach((el) => {
        el.addEventListener("click", () => this.loadVideoById(el.dataset.vidId));
      });
    }

    renderWatchLaterTab(mount) {
      const t = RYTM.i18n.t;
      if (!this.watchLater.length) {
        mount.innerHTML = `<div class="section-sub" style="padding:24px">${t("yt_empty_later")}</div>`;
        return;
      }
      mount.innerHTML = `<div class="card-grid">${this.watchLater.map((v) => videoCardHtml(v)).join("")}</div>`;
      mount.querySelectorAll("[data-vid-id]").forEach((el) => {
        el.addEventListener("click", () => this.loadVideoById(el.dataset.vidId));
      });
    }

    async loadSubscriptions() {
      const [subsRes, feedRes] = await Promise.all([
        RYTM.api.getSubscriptions().catch(() => ({ subscriptions: [] })),
        RYTM.api.getSubscriptionFeed().catch(() => ({ items: [] }))
      ]);
      this.subscriptions = subsRes.subscriptions || [];
      this.subFeed = feedRes.items || [];
      if (this.activeTab === "subscriptions") this.renderActiveTab();
    }

    async loadWatchLater() {
      const res = await RYTM.api.getWatchLater().catch(() => ({ items: [] }));
      this.watchLater = res.items || [];
      if (this.activeTab === "watch-later") this.renderActiveTab();
    }

    updateTimelineHud() {
      const v = this.currentVideo;
      if (!v) return;
      const posMs = this.getCurrentPositionMs();
      const dur = v.duration_ms || 1;
      const pct = Math.max(0, Math.min(100, (posMs / dur) * 100));

      const fill = this.root?.querySelector("#ytScrubFill");
      const timeEl = this.root?.querySelector("#ytTimeDisplay");
      const stampEl = this.root?.querySelector("#ytHandoffStamp");
      if (fill) fill.style.width = `${pct}%`;
      if (timeEl) timeEl.textContent = `${fmtTime(posMs)} / ${fmtTime(dur)}`;
      if (stampEl) stampEl.textContent = fmtTime(posMs);

      const chapters = v.chapters || [];
      let activeIdx = -1;
      for (let i = 0; i < chapters.length; i++) {
        if (posMs >= chapters[i].start_ms) activeIdx = i;
      }
      this.root?.querySelectorAll("#ytChapterRail .chapter-pill").forEach((pill, i) => {
        pill.classList.toggle("active", i === activeIdx);
      });
    }

    startGlowLoop() {
      if (this.glowRaf) return;
      const step = (ts) => {
        this.glowRaf = requestAnimationFrame(step);
        if (document.hidden || ts - this.lastGlowAt < 60) return;
        this.lastGlowAt = ts;

        const glowCanvas = this.root?.querySelector("#ytGlowCanvas");
        const videoEl = this.root?.querySelector("#ytVideoEl");
        if (!glowCanvas) return;
        const gctx = glowCanvas.getContext("2d");
        if (!gctx) return;

        if (videoEl && !videoEl.paused && videoEl.readyState >= 2 && videoEl.videoWidth > 0) {
          try {
            const sctx = this.sampleCanvas.getContext("2d");
            sctx.drawImage(videoEl, 0, 0, 24, 14);
            gctx.globalAlpha = 0.25;
            gctx.drawImage(this.sampleCanvas, 0, 0, glowCanvas.width, glowCanvas.height);
            gctx.globalAlpha = 1;
            return;
          } catch (_) {}
        }

        // Smooth ambient cinema breathing fallback when video is paused or in preview mode
        const t = ts * 0.0005;
        const grad = gctx.createRadialGradient(
          glowCanvas.width * (0.35 + Math.sin(t) * 0.15),
          glowCanvas.height * (0.45 + Math.cos(t * 0.8) * 0.15),
          10,
          glowCanvas.width * 0.5,
          glowCanvas.height * 0.5,
          glowCanvas.width * 0.7
        );
        grad.addColorStop(0, "rgba(130, 96, 255, 0.55)");
        grad.addColorStop(0.6, "rgba(232, 160, 86, 0.35)");
        grad.addColorStop(1, "rgba(10, 12, 18, 0)");
        gctx.clearRect(0, 0, glowCanvas.width, glowCanvas.height);
        gctx.fillStyle = grad;
        gctx.fillRect(0, 0, glowCanvas.width, glowCanvas.height);
      };
      this.glowRaf = requestAnimationFrame(step);
    }
  }

  function videoCardHtml(v) {
    return `
      <div class="media-card" data-vid-id="${escapeAttr(v.id)}">
        <div class="media-thumb-wrap wide">
          <img class="media-thumb" src="${escapeAttr(v.thumbnail_url)}" alt="">
          <span class="thumb-badge">${fmtTime(v.duration_ms)}</span>
        </div>
        <div class="media-title truncate">${escapeHtml(v.title)}</div>
        <div class="media-sub truncate">${escapeHtml(v.channel)}${v.view_count_text ? ` · ${escapeHtml(v.view_count_text)}` : ""}</div>
      </div>
    `;
  }

  function fmtTime(ms) {
    const total = Math.max(0, Math.floor((ms || 0) / 1000));
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    const ss = String(s).padStart(2, "0");
    return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
  }

  function escapeHtml(s) {
    return String(s ?? "").replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");
  }

  function escapeAttr(s) {
    return escapeHtml(s).replaceAll("'", "&#39;");
  }

  RYTM.youtubeAxis = new YouTubeCinemaAxis();
})();
