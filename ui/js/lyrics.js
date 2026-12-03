(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  class LyricsStage {
    constructor() {
      this.container = null;
      this.bundle = null;
      this.activeIndex = -1;
      this.currentTrackId = null;
      this.userScrollUntil = 0;
      this.onSeek = null;
    }

    mount(container, { onSeek } = {}) {
      this.container = container;
      if (onSeek) this.onSeek = onSeek;
      this.render();
    }

    async loadForTrack(track) {
      if (!track || !track.id) {
        this.currentTrackId = null;
        this.bundle = null;
        this.activeIndex = -1;
        this.render();
        return;
      }
      if (this.currentTrackId === track.id && this.bundle) return;
      this.currentTrackId = track.id;
      this.activeIndex = -1;
      try {
        const bundle = await RYTM.api.getLyrics(track.id, track.title, track.artist, track.duration_ms);
        if (this.currentTrackId !== track.id) return;
        this.bundle = bundle;
      } catch (_) {
        this.bundle = { track_id: track.id, synced: false, source: "none", lines: [], plain: null };
      }
      this.render();
    }

    render() {
      if (!this.container) return;
      const t = RYTM.i18n.t;
      const b = this.bundle;
      const isSynced = Boolean(b && b.synced && Array.isArray(b.lines) && b.lines.length > 0);
      const hasPlain = Boolean(b && b.plain && b.plain.trim().length > 0);

      const headerLabel = isSynced ? t("lyrics_title") : t("lyrics_unsynced");
      const sourceLabel = (b && b.source && b.source !== "none") ? b.source.toUpperCase() : "LRCLIB";

      this.container.innerHTML = `
        <div class="lyrics-header">
          <strong style="font-size:14px">${escapeHtml(headerLabel)}</strong>
          <div style="display:flex;gap:6px;align-items:center">
            <span class="tag-pill ${isSynced ? "accent" : ""}">${isSynced ? "SYNCED" : "TEXT"}</span>
            <span class="tag-pill">${escapeHtml(sourceLabel)}</span>
          </div>
        </div>
        <div class="lyrics-scroller" id="lyricsScrollerEl"></div>
      `;

      const scroller = this.container.querySelector("#lyricsScrollerEl");
      scroller.addEventListener("wheel", () => {
        this.userScrollUntil = Date.now() + 4200;
      }, { passive: true });

      if (isSynced) {
        b.lines.forEach((line, idx) => {
          const item = document.createElement("div");
          item.className = "lyric-item";
          item.dataset.index = String(idx);
          item.innerHTML = `${escapeHtml(line.text || "♪")}${line.translation ? `<span class="lyric-translation">${escapeHtml(line.translation)}</span>` : ""}`;
          item.addEventListener("click", () => {
            if (typeof this.onSeek === "function") this.onSeek(line.time_ms);
          });
          scroller.appendChild(item);
        });
      } else if (hasPlain) {
        const pre = document.createElement("div");
        pre.className = "lyrics-plain selectable";
        pre.textContent = b.plain;
        scroller.appendChild(pre);
      } else {
        const empty = document.createElement("div");
        empty.className = "section-sub";
        empty.style.padding = "28px 6px";
        empty.textContent = t("lyrics_empty");
        scroller.appendChild(empty);
      }
    }

    updateTime(positionMs) {
      if (!this.container || !this.bundle || !this.bundle.synced || !this.bundle.lines.length) return;
      const lines = this.bundle.lines;
      let idx = -1;
      for (let i = 0; i < lines.length; i++) {
        if (positionMs >= lines[i].time_ms) idx = i;
        else break;
      }
      if (idx === this.activeIndex) return;
      this.activeIndex = idx;

      const scroller = this.container.querySelector("#lyricsScrollerEl");
      if (!scroller) return;
      const nodes = scroller.querySelectorAll(".lyric-item");
      nodes.forEach((el, i) => {
        el.classList.toggle("active", i === idx);
        el.classList.toggle("past", i < idx);
      });

      if (idx >= 0 && nodes[idx] && Date.now() > this.userScrollUntil) {
        const target = nodes[idx];
        const scrollTop = target.offsetTop - scroller.clientHeight * 0.36;
        scroller.scrollTo({ top: Math.max(0, scrollTop), behavior: "smooth" });
      }
    }
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  RYTM.lyrics = new LyricsStage();
})();
