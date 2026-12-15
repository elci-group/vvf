/* Copyright (c) 2026 VVF contributors · SPDX-License-Identifier: MIT */
"use strict";
(() => {
  const report = window.REPORT_DATA;
  const $ = id => document.getElementById(id);
  if (!report) {
    const error = document.createElement("p");
    error.className = "fatal wrap";
    error.textContent = "Report images and data have not finished exporting. Refresh once the build completes.";
    document.querySelector("main").prepend(error);
    return;
  }
  const query = new URLSearchParams(location.hash.slice(1));
  const state = {
    clip: report.datasets.some(d => d.id === query.get("clip")) ? query.get("clip") : "4k-long",
    n: /^\d$/.test(query.get("n") || "") && Number(query.get("n")) <= 8 ? Number(query.get("n")) : 1,
    mode: query.get("mode") === "fixed" ? "fixed" : "worst",
    layout: query.get("view") === "wipe" ? "wipe" : "split",
    render: 0,
  };
  const sourceButtons = report.datasets.map(dataset => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = dataset.title;
    button.dataset.clip = dataset.id;
    button.addEventListener("click", () => { state.clip = dataset.id; buildGallery(); render(); });
    $("sources").append(button);
    return button;
  });
  const levelButtons = Array.from({length: 9}, (_, n) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = String(n);
    button.setAttribute("aria-label", n === 0 ? "dN 0, exact reference" : `dN ${n}`);
    button.addEventListener("click", () => { state.n = n; render(); });
    $("level-buttons").append(button);
    return button;
  });
  const dataset = () => report.datasets.find(d => d.id === state.clip);
  const db = n => n === null ? "Exact" : `${n.toFixed(1)} dB`;
  const seconds = value => `${value.toFixed(3)} s`;
  const pressed = (button, yes) => button.setAttribute("aria-pressed", String(yes));
  const imageCache = new Map();
  function preload(path) {
    if (!imageCache.has(path)) {
      const pending = new Promise((resolve, reject) => {
        const image = new Image();
        image.onload = () => resolve(image);
        image.onerror = () => reject(new Error(`Cannot load ${path}`));
        image.src = path;
      });
      // Deduplicate only in-flight requests. A fulfilled promise is not proof
      // that the browser still retains the decoded pixels after cache eviction.
      imageCache.set(path, pending.finally(() => imageCache.delete(path)));
    }
    return imageCache.get(path);
  }
  function url() {
    const values = new URLSearchParams({clip: state.clip, n: state.n, mode: state.mode, view: state.layout});
    history.replaceState(null, "", `#${values}`);
  }
  function buildGallery() {
    const d = dataset();
    $("gallery").replaceChildren();
    d.gallery.forEach(item => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "gallery-card";
      button.dataset.n = item.n;
      button.setAttribute("aria-label", `Inspect dN ${item.n}, output slot ${item.tick}, canonical source frame ${item.provenance.tile_canonical_frame}, tile PSNR ${item.tile_metrics.psnr_db.toFixed(1)} decibels`);
      const image = document.createElement("img");
      image.src = item.crops.decoded;
      image.alt = `Worst measured ${d.title} tile at dN=${item.n}`;
      image.loading = "lazy";
      image.width = item.rect.width;
      image.height = item.rect.height;
      const info = document.createElement("span");
      info.className = "gallery-info";
      const label = document.createElement("strong");
      label.textContent = `dN=${item.n}`;
      const details = document.createElement("small");
      const origin = item.provenance.tile_canonical_frame;
      details.textContent = `Output #${item.tick}\nSource #${origin} · ${item.tick - origin}f old\nTile ${item.tile_metrics.psnr_db.toFixed(1)} dB`;
      details.style.whiteSpace = "pre-line";
      info.append(label, details);
      button.append(image, info);
      button.addEventListener("click", () => {
        state.n = item.n;
        state.mode = "worst";
        render();
        $("comparison").scrollIntoView({block: "start"});
      });
      $("gallery").append(button);
    });
  }
  function renderLayout() {
    $("split-view").hidden = state.layout !== "split";
    $("wipe-view").hidden = state.layout !== "wipe";
    document.querySelectorAll("[data-layout]").forEach(button => pressed(button, button.dataset.layout === state.layout));
  }
  async function render() {
    const generation = ++state.render;
    const d = dataset();
    const n = state.n;
    const item = d[state.mode][String(n)];
    const measured = d.curves[`d${n}`];
    const provenance = item.provenance;
    const canonical = provenance.canonical_frame;
    const tileSource = provenance.tile_canonical_frame;
    const sourceName = canonical === null ? `mixed #${provenance.canonical_frames.join(", #")}` : `#${canonical}`;
    sourceButtons.forEach(button => pressed(button, button.dataset.clip === state.clip));
    levelButtons.forEach((button, index) => pressed(button, index === n));
    document.querySelectorAll("[data-mode]").forEach(button => pressed(button, button.dataset.mode === state.mode));
    document.querySelectorAll(".gallery-card").forEach(button => pressed(button, Number(button.dataset.n) === n && state.mode === "worst"));
    $("level").value = String(n);
    $("level-output").textContent = `dN=${n}`;
    $("level").setAttribute("aria-valuetext", n === 0 ? "dN 0, exact" : `dN ${n}`);
    $("resolution").textContent = `${d.width} × ${d.height} · requested output #${item.tick} · canonical source ${sourceName}`;
    const description = state.mode === "fixed" ? "Requested output time fixed to the dN=7 selection" : n === 0 ? "Exact baseline at dN=1’s selected point" : "Worst measured tile-frame for this dN";
    $("selection-note").replaceChildren();
    const bold = document.createElement("strong");
    bold.textContent = description;
    $("selection-note").append(bold, ` · Output #${item.tick} / ${seconds(item.timestamp_s)} · brick ${item.brick}, tile ${item.tile}. Requested output time and crop ${state.mode === "fixed" ? "stay fixed as N changes; the canonical source may change." : "may differ between levels."}`);
    $("output-identity").textContent = `#${item.tick}`;
    $("source-identity").textContent = sourceName;
    $("frame-age").textContent = `${provenance.tile_lag_frames} frame${provenance.tile_lag_frames === 1 ? "" : "s"} / ${provenance.tile_lag_ms.toFixed(1)} ms`;
    document.querySelector(".frame-identity").classList.toggle("same-moment", provenance.canonical_frames.every(frame => frame === item.tick));
    $("identity-explanation").textContent = canonical === item.tick
      ? `Same canonical moment. dN=${n} reconstructs source #${item.tick} exactly at this output slot; this frame has not been held. Identical pictures here are expected.`
      : canonical === null
        ? `Mixed canonical moments. Output #${item.tick} combines tiles from different source frames. The selected tile is an unchanged copy of canonical #${tileSource}.`
        : `Different canonical moments. Output slot #${item.tick} displays an unchanged copy of source #${canonical}, ${provenance.lag_frames} frame${provenance.lag_frames === 1 ? "" : "s"} earlier. The measured difference is temporal mismatch, not spatial degradation of source #${item.tick}.`;
    $("identity-proof").textContent = `Canonical asset SHA-256: ${d.source_sha256}\nRequested output slot: ${item.tick}\nCanonical source frame(s): ${provenance.canonical_frames.join(", ")}\nSelected tile canonical source: ${tileSource}\nWhole-frame canonical pixel equality: ${provenance.whole_frame_canonical_pixels_verified ? "VERIFIED by independent exact decode" : "mixed origins; selected tile verified"}\nRequested-frame RGB SHA-256: ${provenance.requested_rgb_sha256}\nOutput RGB SHA-256: ${provenance.output_rgb_sha256}\nCanonical-source RGB SHA-256: ${provenance.canonical_rgb_sha256 || "not a single canonical frame"}`;
    $("frame-psnr").textContent = db(item.frame_metrics.psnr_db);
    $("tile-psnr").textContent = db(item.tile_metrics.psnr_db);
    $("tile-peak").textContent = String(item.tile_metrics.max_error);
    const saved = 100 * (1 - measured.median_paired_cpu_ratio);
    $("cpu-saved").textContent = `${saved < 0 ? "−" : ""}${Math.abs(saved).toFixed(1)}%`;
    $("cpu-saved").title = n === 1 ? "Small dN=1 differences lie within timing variation on the 4K samples." : "Measured over selected bricks, not this screenshot alone.";
    $("crop-detail").textContent = `${item.rect.width} × ${item.rect.height} native pixels · x=${item.rect.x}, y=${item.rect.y} · requested #${item.tick} / canonical source #${tileSource}`;
    $("reference-label").textContent = `REFERENCE / CANONICAL #${item.tick}`;
    $("wipe-reference-label").textContent = `REFERENCE / SOURCE #${item.tick}`;
    $("candidate-label").textContent = `dN=${n} / CANONICAL ${sourceName}`;
    $("wipe-label").textContent = `dN=${n} / SOURCE ${sourceName}`;
    $("crop-decoded-label").textContent = `dN=${n} / source #${tileSource}`;
    $("viewer").style.setProperty("--ratio", String(d.width / d.height));
    document.querySelectorAll(".tile-mark").forEach(mark => {
      Object.assign(mark.style, {left: `${100 * item.rect.x / d.width}%`, top: `${100 * item.rect.y / d.height}%`, width: `${100 * item.rect.width / d.width}%`, height: `${100 * item.rect.height / d.height}%`});
    });
    $("comparison").classList.add("loading");
    $("viewer").classList.add("loading");
    $("viewer").setAttribute("aria-busy", "true");
    $("viewer-status").textContent = "Loading verified frames…";
    renderLayout();
    url();
    try {
      await Promise.all([item.reference, item.candidate, ...Object.values(item.crops)].map(preload));
      if (generation !== state.render) return;
      $("exact-frame").src = item.reference;
      $("candidate-frame").src = item.candidate;
      $("wipe-exact").src = item.reference;
      $("wipe-candidate").src = item.candidate;
      $("exact-frame").alt = `Exact ${d.title} frame ${item.tick}`;
      $("candidate-frame").alt = `${d.title} requested output ${item.tick} at dN=${n}, showing canonical source ${sourceName}`;
      $("crop-decoded").alt = `${d.title} sampled tile at dN=${n}, canonical source frame ${tileSource}, requested output ${item.tick}`;
      $("exact-download").href = item.reference;
      $("candidate-download").href = item.candidate;
      for (const kind of ["exact", "decoded", "difference"]) {
        $(`crop-${kind}`).src = item.crops[kind];
        $(`crop-${kind}-link`).href = item.crops[kind];
        $(`crop-${kind}-open`).href = item.crops[kind];
      }
      await Promise.all(["exact-frame", "candidate-frame", "wipe-exact", "wipe-candidate", "crop-exact", "crop-decoded", "crop-difference"].map(id => $(id).decode()));
      if (generation !== state.render) return;
      $("comparison").classList.remove("loading");
      $("viewer").classList.remove("loading");
      $("viewer").setAttribute("aria-busy", "false");
      $("viewer-status").textContent = `Canonical source pixels independently verified · output #${item.tick} uses source ${sourceName} · ${canonical === item.tick ? "same moment" : "temporal hold, not same-moment spatial reconstruction"}`;
    } catch (error) {
      if (generation !== state.render) return;
      $("viewer-status").textContent = "A report image failed to load. Reload or open its native PNG link.";
      $("viewer").setAttribute("aria-busy", "false");
      console.error(error);
    }
  }
  $("level").addEventListener("input", event => { state.n = Number(event.target.value); render(); });
  document.querySelectorAll("[data-mode]").forEach(button => button.addEventListener("click", () => { state.mode = button.dataset.mode; render(); }));
  document.querySelectorAll("[data-layout]").forEach(button => button.addEventListener("click", () => { state.layout = button.dataset.layout; renderLayout(); url(); }));
  $("mark-tile").addEventListener("change", event => $("viewer").classList.toggle("no-mark", !event.target.checked));
  $("wipe").addEventListener("input", event => {
    document.querySelector(".wipe-image").style.setProperty("--reveal", `${event.target.value}%`);
    $("wipe-output").textContent = `${event.target.value}%`;
  });
  $("inspect-cliff").addEventListener("click", () => {
    state.clip = "4k-long"; state.n = 7; state.mode = "fixed";
    buildGallery(); render(); $("comparison").scrollIntoView({block: "start"});
  });
  buildGallery();
  render();
})();
