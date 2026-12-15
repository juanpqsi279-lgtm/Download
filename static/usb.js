(() => {
  "use strict";

  const usbState = {
    desktopReady: false,
    drives: [],
    selectedRoot: null,
    currentRel: "",
    currentPath: "",
    browseData: null,
    selectedPaths: new Set(),
    searchQuery: "",

    analyzedMedia: null,
    selectedPlaylistIndices: new Set(),
    audioFormat: "mp3",
    audioBitrate: 192,

    activeJobId: null,
    eventSource: null,
    pollTimer: null,

    coverBustMap: new Map(),
    previewPath: null,
    moveTargetPaths: [],
    moveDestRel: "",
    libraryItems: [],
    copyLibSelected: new Set(),
  };

  const els = {
    sidebarUsbBtn: document.getElementById("sidebarUsbBtn"),
    sidebarUsbCount: document.getElementById("sidebarUsbCount"),
    viewUsb: document.getElementById("viewUsb"),

    usbFsBadge: document.getElementById("usbFsBadge"),
    usbSubtext: document.getElementById("usbSubtext"),
    usbRefreshDrivesBtn: document.getElementById("usbRefreshDrivesBtn"),
    usbOpenFolderBtn: document.getElementById("usbOpenFolderBtn"),
    usbEjectBtn: document.getElementById("usbEjectBtn"),
    usbDriveList: document.getElementById("usbDriveList"),
    usbStorageWrap: document.getElementById("usbStorageWrap"),
    usbStorageLabel: document.getElementById("usbStorageLabel"),
    usbStoragePercent: document.getElementById("usbStoragePercent"),
    usbStorageFill: document.getElementById("usbStorageFill"),
    usbEmptyState: document.getElementById("usbEmptyState"),
    usbStatusBanner: document.getElementById("usbStatusBanner"),

    usbBurnerCard: document.getElementById("usbBurnerCard"),
    usbDestIndicator: document.getElementById("usbDestIndicator"),
    usbOpenCopyLibraryBtn: document.getElementById("usbOpenCopyLibraryBtn"),
    usbAnalyzeForm: document.getElementById("usbAnalyzeForm"),
    usbUrlInput: document.getElementById("usbUrlInput"),
    usbPasteBtn: document.getElementById("usbPasteBtn"),
    usbAnalyzeBtn: document.getElementById("usbAnalyzeBtn"),
    usbFormatPills: document.getElementById("usbFormatPills"),
    usbBitrateBlock: document.getElementById("usbBitrateBlock"),
    usbBitratePills: document.getElementById("usbBitratePills"),
    usbOptEmbedMeta: document.getElementById("usbOptEmbedMeta"),
    usbOptCarSafe: document.getElementById("usbOptCarSafe"),
    usbOptNumbering: document.getElementById("usbOptNumbering"),

    usbMediaPreview: document.getElementById("usbMediaPreview"),
    usbMediaThumb: document.getElementById("usbMediaThumb"),
    usbMediaPlatform: document.getElementById("usbMediaPlatform"),
    usbMediaDuration: document.getElementById("usbMediaDuration"),
    usbMediaTitle: document.getElementById("usbMediaTitle"),
    usbMediaUploader: document.getElementById("usbMediaUploader"),
    usbClearAnalyzedBtn: document.getElementById("usbClearAnalyzedBtn"),
    usbPlaylistScopeBar: document.getElementById("usbPlaylistScopeBar"),
    usbScopeSingleBtn: document.getElementById("usbScopeSingleBtn"),
    usbScopePlaylistBtn: document.getElementById("usbScopePlaylistBtn"),
    usbPlaylistPanel: document.getElementById("usbPlaylistPanel"),
    usbPlaylistSummary: document.getElementById("usbPlaylistSummary"),
    usbCreatePlFolder: document.getElementById("usbCreatePlFolder"),
    usbPlSelectAllBtn: document.getElementById("usbPlSelectAllBtn"),
    usbPlSelectNoneBtn: document.getElementById("usbPlSelectNoneBtn"),
    usbPlaylistList: document.getElementById("usbPlaylistList"),
    usbStartBurnBtn: document.getElementById("usbStartBurnBtn"),

    usbProgressCard: document.getElementById("usbProgressCard"),
    usbProgressTitle: document.getElementById("usbProgressTitle"),
    usbProgressPercent: document.getElementById("usbProgressPercent"),
    usbProgressFill: document.getElementById("usbProgressFill"),
    usbProgressStage: document.getElementById("usbProgressStage"),
    usbCancelBurnBtn: document.getElementById("usbCancelBurnBtn"),

    usbBrowserCard: document.getElementById("usbBrowserCard"),
    usbBreadcrumbs: document.getElementById("usbBreadcrumbs"),
    usbSearchInput: document.getElementById("usbSearchInput"),
    usbNewFolderBtn: document.getElementById("usbNewFolderBtn"),
    usbOrganizeSelect: document.getElementById("usbOrganizeSelect"),

    usbPreviewBar: document.getElementById("usbPreviewBar"),
    usbPreviewPlayBtn: document.getElementById("usbPreviewPlayBtn"),
    usbPreviewTitle: document.getElementById("usbPreviewTitle"),
    usbPreviewSub: document.getElementById("usbPreviewSub"),
    usbPreviewSeek: document.getElementById("usbPreviewSeek"),
    usbPreviewTime: document.getElementById("usbPreviewTime"),
    usbPreviewCloseBtn: document.getElementById("usbPreviewCloseBtn"),
    usbPreviewAudio: document.getElementById("usbPreviewAudio"),

    usbSelectionBar: document.getElementById("usbSelectionBar"),
    usbSelectAllCheck: document.getElementById("usbSelectAllCheck"),
    usbSelectedCountLabel: document.getElementById("usbSelectedCountLabel"),
    usbBatchTagBtn: document.getElementById("usbBatchTagBtn"),
    usbBatchMoveBtn: document.getElementById("usbBatchMoveBtn"),
    usbBatchDeleteBtn: document.getElementById("usbBatchDeleteBtn"),
    usbEntriesList: document.getElementById("usbEntriesList"),

    usbMoveModal: document.getElementById("usbMoveModal"),
    usbMoveModalSub: document.getElementById("usbMoveModalSub"),
    closeUsbMoveModalBtn: document.getElementById("closeUsbMoveModalBtn"),
    usbMoveFolderList: document.getElementById("usbMoveFolderList"),
    cancelUsbMoveBtn: document.getElementById("cancelUsbMoveBtn"),
    confirmUsbMoveBtn: document.getElementById("confirmUsbMoveBtn"),

    usbCopyLibraryModal: document.getElementById("usbCopyLibraryModal"),
    closeUsbCopyLibBtn: document.getElementById("closeUsbCopyLibBtn"),
    usbCopyLibSearch: document.getElementById("usbCopyLibSearch"),
    usbCopyLibCarSafe: document.getElementById("usbCopyLibCarSafe"),
    usbCopyLibRenumber: document.getElementById("usbCopyLibRenumber"),
    usbCopyLibSelectAllBtn: document.getElementById("usbCopyLibSelectAllBtn"),
    usbCopyLibList: document.getElementById("usbCopyLibList"),
    cancelUsbCopyLibBtn: document.getElementById("cancelUsbCopyLibBtn"),
    confirmUsbCopyLibBtn: document.getElementById("confirmUsbCopyLibBtn"),
  };

  if (!els.viewUsb) {
    return;
  }

  function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
    if (bytes === 0) return "0 B";
    const units = ["B", "KB", "MB", "GB", "TB"];
    let val = bytes;
    let idx = 0;
    while (val >= 1024 && idx < units.length - 1) {
      val /= 1024;
      idx += 1;
    }
    return `${val >= 100 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
  }

  function formatDuration(sec) {
    if (!Number.isFinite(sec) || sec <= 0) return "";
    const total = Math.floor(sec);
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
    return `${m}:${String(s).padStart(2, "0")}`;
  }

  function showStatus(msg, isError = false) {
    if (!els.usbStatusBanner) return;
    if (!msg) {
      els.usbStatusBanner.hidden = true;
      els.usbStatusBanner.textContent = "";
      return;
    }
    els.usbStatusBanner.textContent = msg;
    els.usbStatusBanner.className = `usb-status-banner ${isError ? "is-error" : "is-ok"}`;
    els.usbStatusBanner.hidden = false;
  }

  function clearStatus() {
    showStatus("");
  }

  function getActiveDrive() {
    return usbState.drives.find((d) => d.root_path === usbState.selectedRoot) || null;
  }

  function usbCoverUrl(track, bust = false) {
    if (!track || !usbState.selectedRoot) return "";
    const ver = bust ? Date.now() : (usbState.coverBustMap.get(track.path) || track.mtime || 1);
    return `/api/usb/cover?root=${encodeURIComponent(usbState.selectedRoot)}&path=${encodeURIComponent(track.path)}&v=${encodeURIComponent(String(ver))}`;
  }

  function releasePreviewAudio() {
    const audio = els.usbPreviewAudio;
    usbState.previewPath = null;
    if (els.usbPreviewBar) els.usbPreviewBar.hidden = true;
    if (!audio) return;
    try {
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
    } catch {
      // Ignore cleanup errors
    }
  }

  function playPreviewTrack(track) {
    if (!track || !usbState.selectedRoot || !els.usbPreviewAudio) return;
    releasePreviewAudio();
    usbState.previewPath = track.path;
    els.usbPreviewTitle.textContent = track.title || track.filename || "Pista";
    els.usbPreviewSub.textContent = [track.artist, track.album].filter(Boolean).join(" · ") || track.ext || "USB";
    els.usbPreviewSeek.value = "0";
    els.usbPreviewTime.textContent = "0:00 / " + (formatDuration(track.duration) || "0:00");
    els.usbPreviewPlayBtn.textContent = "Pausar";
    els.usbPreviewBar.hidden = false;
    els.usbPreviewAudio.src = `/api/usb/stream?root=${encodeURIComponent(usbState.selectedRoot)}&path=${encodeURIComponent(track.path)}`;
    els.usbPreviewAudio.play().catch((err) => {
      showStatus(`No se pudo reproducir el archivo desde la USB: ${err?.message || "error de audio"}`, true);
    });
  }

  async function refreshDrives({ keepSelection = true, browseAfter = true } = {}) {
    if (!usbState.desktopReady) return;
    try {
      const resp = await fetch("/api/usb/drives");
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudieron consultar las unidades USB.");
      const drives = Array.isArray(data.drives) ? data.drives : [];
      usbState.drives = drives;

      if (els.sidebarUsbCount) {
        els.sidebarUsbCount.textContent = String(drives.length);
        els.sidebarUsbCount.hidden = drives.length === 0;
      }

      if (keepSelection && usbState.selectedRoot && drives.some((d) => d.root_path === usbState.selectedRoot)) {
        // Keep current selection
      } else {
        usbState.selectedRoot = drives.length > 0 ? drives[0].root_path : null;
        usbState.currentRel = "";
        usbState.selectedPaths.clear();
      }

      renderDrivesHeader();
      if (browseAfter && usbState.selectedRoot) {
        await browseCurrentDirectory();
      } else if (!usbState.selectedRoot) {
        releasePreviewAudio();
        usbState.browseData = null;
        els.usbBurnerCard.hidden = true;
        els.usbBrowserCard.hidden = true;
      }
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error detectando unidades USB.", true);
    }
  }

  function renderDrivesHeader() {
    const drives = usbState.drives;
    const active = getActiveDrive();

    els.usbDriveList.innerHTML = "";
    drives.forEach((drv) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `usb-drive-pill${active && active.root_path === drv.root_path ? " is-active" : ""}`;
      const freeText = formatBytes(drv.free_bytes);
      btn.innerHTML = `<strong>${escapeHtml(drv.display_name)}</strong><span>${escapeHtml(drv.filesystem)} · ${escapeHtml(freeText)} libres</span>`;
      btn.addEventListener("click", () => {
        if (usbState.selectedRoot === drv.root_path) return;
        releasePreviewAudio();
        usbState.selectedRoot = drv.root_path;
        usbState.currentRel = "";
        usbState.selectedPaths.clear();
        clearStatus();
        renderDrivesHeader();
        browseCurrentDirectory();
      });
      els.usbDriveList.appendChild(btn);
    });

    const hasDrive = Boolean(active);
    els.usbEmptyState.hidden = hasDrive;
    els.usbStorageWrap.hidden = !hasDrive;
    els.usbFsBadge.hidden = !hasDrive;
    els.usbOpenFolderBtn.disabled = !hasDrive;
    els.usbEjectBtn.disabled = !hasDrive;

    if (active) {
      els.usbFsBadge.textContent = active.filesystem || "USB";
      els.usbStorageLabel.textContent = `${formatBytes(active.free_bytes)} libres de ${formatBytes(active.total_bytes)}`;
      els.usbStoragePercent.textContent = `${active.used_percent}% usado`;
      els.usbStorageFill.style.width = `${Math.min(100, Math.max(0, active.used_percent || 0))}%`;
      els.usbBurnerCard.hidden = false;
      els.usbBrowserCard.hidden = false;
    }
  }

  async function browseCurrentDirectory() {
    const active = getActiveDrive();
    if (!active) return;
    try {
      const url = `/api/usb/browse?root=${encodeURIComponent(active.root_path)}&path=${encodeURIComponent(usbState.currentRel)}`;
      const resp = await fetch(url);
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) {
        if (resp.status === 404 && usbState.currentRel) {
          usbState.currentRel = "";
          return browseCurrentDirectory();
        }
        throw new Error(data.detail || "No se pudo leer el contenido de la USB.");
      }

      usbState.browseData = data;
      usbState.currentRel = data.current_rel || "";
      usbState.currentPath = data.current_path || active.root_path;

      if (data.drive) {
        const idx = usbState.drives.findIndex((d) => d.root_path === data.drive.root_path);
        if (idx >= 0) usbState.drives[idx] = data.drive;
        renderDrivesHeader();
      }

      const validPaths = new Set([
        ...(data.folders || []).map((f) => f.path),
        ...(data.files || []).map((f) => f.path),
      ]);
      for (const p of Array.from(usbState.selectedPaths)) {
        if (!validPaths.has(p)) usbState.selectedPaths.delete(p);
      }

      renderDestinationIndicator();
      renderBreadcrumbs();
      renderEntriesList();
      renderSelectionBar();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error cargando carpeta USB.", true);
    }
  }

  function renderDestinationIndicator() {
    const active = getActiveDrive();
    if (!active) return;
    els.usbDestIndicator.textContent = usbState.currentRel
      ? `${active.label} / ${usbState.currentRel}`
      : `${active.label} (Raíz)`;
  }

  function renderBreadcrumbs() {
    const crumbs = (usbState.browseData && usbState.browseData.breadcrumbs) || [];
    els.usbBreadcrumbs.innerHTML = "";
    crumbs.forEach((crumb, idx) => {
      if (idx > 0) {
        const sep = document.createElement("span");
        sep.className = "usb-crumb-sep";
        sep.textContent = "/";
        els.usbBreadcrumbs.appendChild(sep);
      }
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `usb-crumb-btn${idx === crumbs.length - 1 ? " is-current" : ""}`;
      btn.textContent = crumb.name;
      btn.addEventListener("click", () => {
        if (crumb.rel_path === usbState.currentRel) return;
        usbState.currentRel = crumb.rel_path;
        usbState.selectedPaths.clear();
        browseCurrentDirectory();
      });
      els.usbBreadcrumbs.appendChild(btn);
    });
  }

  function renderSelectionBar() {
    const count = usbState.selectedPaths.size;
    els.usbSelectionBar.hidden = count === 0;
    if (count === 0) {
      els.usbSelectAllCheck.checked = false;
      return;
    }
    els.usbSelectedCountLabel.textContent = `${count} seleccionado${count === 1 ? "" : "s"}`;
    const allFiles = (usbState.browseData && usbState.browseData.files) || [];
    const selectedAudioCount = allFiles.filter(
      (f) => usbState.selectedPaths.has(f.path) && f.kind === "audio",
    ).length;
    els.usbBatchTagBtn.hidden = selectedAudioCount === 0;
  }

  function renderEntriesList() {
    const data = usbState.browseData;
    if (!data) return;

    const query = usbState.searchQuery.trim().toLowerCase();
    const folders = (data.folders || []).filter((f) =>
      !query || f.name.toLowerCase().includes(query),
    );
    const files = (data.files || []).filter((f) => {
      if (!query) return true;
      const hay = [f.title, f.artist, f.album, f.filename, f.genre].join(" ").toLowerCase();
      return hay.includes(query);
    });

    els.usbEntriesList.innerHTML = "";
    if (folders.length === 0 && files.length === 0) {
      const empty = document.createElement("div");
      empty.className = "usb-entries-empty";
      empty.textContent = query
        ? "Ninguna carpeta o canción coincide con tu búsqueda."
        : "Esta carpeta está vacía. Graba un enlace arriba, copia desde tu biblioteca o crea una carpeta nueva.";
      els.usbEntriesList.appendChild(empty);
      return;
    }

    folders.forEach((folder) => {
      const row = document.createElement("div");
      row.className = "usb-entry-row is-folder";

      const check = document.createElement("input");
      check.type = "checkbox";
      check.className = "usb-row-check";
      check.checked = usbState.selectedPaths.has(folder.path);
      check.addEventListener("change", () => {
        if (check.checked) usbState.selectedPaths.add(folder.path);
        else usbState.selectedPaths.delete(folder.path);
        renderSelectionBar();
      });

      const openArea = document.createElement("button");
      openArea.type = "button";
      openArea.className = "usb-entry-main";
      openArea.innerHTML = `
        <span class="usb-folder-icon" aria-hidden="true">📁</span>
        <div class="usb-entry-copy">
          <strong>${escapeHtml(folder.name)}</strong>
          <span>${folder.audio_count} pista${folder.audio_count === 1 ? "" : "s"} · ${folder.item_count} elemento${folder.item_count === 1 ? "" : "s"}</span>
        </div>
      `;
      openArea.addEventListener("click", () => {
        usbState.currentRel = folder.rel_path;
        usbState.selectedPaths.clear();
        browseCurrentDirectory();
      });

      const actions = document.createElement("div");
      actions.className = "usb-entry-actions";
      actions.append(
        makeActionBtn("Renombrar", () => promptRenameEntry(folder.path, folder.name, true)),
        makeActionBtn("Mover", () => openMoveModal([folder.path])),
        makeActionBtn("Eliminar", () => confirmDeleteEntries([folder.path], folder.name), "usb-danger-text"),
      );

      row.append(check, openArea, actions);
      els.usbEntriesList.appendChild(row);
    });

    files.forEach((track) => {
      const row = document.createElement("div");
      row.className = "usb-entry-row";

      const check = document.createElement("input");
      check.type = "checkbox";
      check.className = "usb-row-check";
      check.checked = usbState.selectedPaths.has(track.path);
      check.addEventListener("change", () => {
        if (check.checked) usbState.selectedPaths.add(track.path);
        else usbState.selectedPaths.delete(track.path);
        renderSelectionBar();
      });

      const thumbBox = document.createElement("div");
      thumbBox.className = "usb-track-thumb";
      if (track.has_cover) {
        const img = document.createElement("img");
        img.alt = "";
        img.loading = "lazy";
        img.src = usbCoverUrl(track);
        img.addEventListener("error", () => {
          img.remove();
          thumbBox.textContent = "♪";
        });
        thumbBox.appendChild(img);
      } else {
        thumbBox.textContent = track.kind === "video" ? "🎬" : "♪";
      }

      const main = document.createElement("div");
      main.className = "usb-entry-copy";
      const titleLine = document.createElement("div");
      titleLine.className = "usb-track-title-line";
      const strong = document.createElement("strong");
      strong.textContent = track.title || track.filename;
      titleLine.appendChild(strong);

      if (track.has_cover || track.artist || track.album) {
        const tagBadge = document.createElement("span");
        tagBadge.className = "usb-embedded-badge";
        tagBadge.textContent = track.has_cover ? "Tags + Carátula" : "Tags ID3";
        tagBadge.title = "Metadatos incrustados directamente dentro del archivo";
        titleLine.appendChild(tagBadge);
      }

      const subParts = [
        track.artist || null,
        track.album || null,
        track.year || null,
        track.ext || null,
        track.bitrate ? `${track.bitrate} kbps` : null,
        formatDuration(track.duration) || null,
        formatBytes(track.size),
      ].filter(Boolean);
      const sub = document.createElement("span");
      sub.textContent = subParts.join(" · ");

      const fnameLine = document.createElement("span");
      fnameLine.className = "usb-filename-sub";
      fnameLine.textContent = track.filename;

      main.append(titleLine, sub, fnameLine);

      const actions = document.createElement("div");
      actions.className = "usb-entry-actions";
      actions.append(
        makeActionBtn("▶", () => playPreviewTrack(track), "is-play"),
      );
      if (track.kind === "audio") {
        actions.append(makeActionBtn("Metadatos", () => openUsbMetadataEditor(track)));
      }
      actions.append(
        makeActionBtn("Renombrar", () => promptRenameEntry(track.path, track.filename, false)),
        makeActionBtn("Mover", () => openMoveModal([track.path])),
        makeActionBtn("Eliminar", () => confirmDeleteEntries([track.path], track.filename), "usb-danger-text"),
      );

      row.append(check, thumbBox, main, actions);
      els.usbEntriesList.appendChild(row);
    });
  }

  function makeActionBtn(label, onClick, extraClass = "") {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `usb-row-action-btn ${extraClass}`.trim();
    btn.textContent = label;
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      onClick();
    });
    return btn;
  }

  function openUsbMetadataEditor(track) {
    const active = getActiveDrive();
    if (!active || !window.ExclaimPlayer || typeof window.ExclaimPlayer.openExternalMetadataModal !== "function") {
      showStatus("El editor de metadatos no está disponible en este momento.", true);
      return;
    }
    window.ExclaimPlayer.openExternalMetadataModal(track, {
      endpoint: "/api/usb/metadata/apply",
      extraPayload: { root: active.root_path },
      prepareSave: async () => {
        releasePreviewAudio();
      },
      getCoverUrl: (item, bust = false) => usbCoverUrl(item, bust),
      onApplied: async (updated) => {
        if (updated) {
          usbState.coverBustMap.set(updated.path, Date.now());
        }
        await browseCurrentDirectory();
      },
    });
  }

  function openUsbBatchMetadataEditor() {
    const active = getActiveDrive();
    const files = (usbState.browseData && usbState.browseData.files) || [];
    const selectedAudio = files.filter((f) => usbState.selectedPaths.has(f.path) && f.kind === "audio");
    if (!active || !selectedAudio.length) return;
    if (!window.ExclaimPlayer || typeof window.ExclaimPlayer.openExternalBatchMetadataModal !== "function") return;

    window.ExclaimPlayer.openExternalBatchMetadataModal(
      selectedAudio,
      usbState.currentRel || active.label,
      {
        endpoint: "/api/usb/metadata/apply",
        extraPayload: { root: active.root_path },
        prepareSave: async () => {
          releasePreviewAudio();
        },
        getCoverUrl: (item, bust = false) => usbCoverUrl(item, bust),
        onApplied: async () => {
          selectedAudio.forEach((item) => usbState.coverBustMap.set(item.path, Date.now()));
          await browseCurrentDirectory();
        },
      },
    );
  }

  async function createNewFolder() {
    const active = getActiveDrive();
    if (!active) return;
    const raw = window.prompt("Nombre de la nueva carpeta en la USB:", "Musica");
    if (!raw || !raw.trim()) return;
    clearStatus();
    try {
      const resp = await fetch("/api/usb/mkdir", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          root: active.root_path,
          parent_rel: usbState.currentRel,
          name: raw.trim(),
          car_safe: Boolean(els.usbOptCarSafe && els.usbOptCarSafe.checked),
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo crear la carpeta.");
      showStatus(`Carpeta '${data.folder?.name || raw.trim()}' creada en la USB.`);
      await browseCurrentDirectory();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error creando carpeta.", true);
    }
  }

  async function promptRenameEntry(targetPath, currentName, isFolder) {
    const active = getActiveDrive();
    if (!active) return;
    const promptTitle = isFolder ? "Nuevo nombre para la carpeta:" : "Nuevo nombre para el archivo:";
    const nextName = window.prompt(promptTitle, currentName);
    if (!nextName || !nextName.trim() || nextName.trim() === currentName) return;

    releasePreviewAudio();
    clearStatus();
    try {
      const resp = await fetch("/api/usb/rename", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          root: active.root_path,
          path: targetPath,
          new_name: nextName.trim(),
          car_safe: Boolean(els.usbOptCarSafe && els.usbOptCarSafe.checked),
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo renombrar el elemento.");
      showStatus(`Renombrado a '${data.name}'.`);
      await browseCurrentDirectory();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error al renombrar.", true);
    }
  }

  async function confirmDeleteEntries(paths, labelText = null) {
    const active = getActiveDrive();
    if (!active || !paths.length) return;
    const desc = labelText || `${paths.length} elementos seleccionados`;
    if (!window.confirm(`¿Eliminar permanentemente de la USB: ${desc}?`)) return;

    releasePreviewAudio();
    clearStatus();
    try {
      const resp = await fetch("/api/usb/delete", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ root: active.root_path, paths }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo eliminar.");
      paths.forEach((p) => usbState.selectedPaths.delete(p));
      const errMsg = Array.isArray(data.errors) && data.errors.length ? ` (${data.errors.join("; ")})` : "";
      showStatus(`Eliminados ${data.deleted_count || 0} elemento(s) de la USB.${errMsg}`, Boolean(errMsg));
      await browseCurrentDirectory();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error eliminando elementos.", true);
    }
  }

  function openMoveModal(paths) {
    const active = getActiveDrive();
    const folders = (usbState.browseData && usbState.browseData.all_folders) || [];
    if (!active || !paths.length) return;

    usbState.moveTargetPaths = paths.slice();
    usbState.moveDestRel = usbState.currentRel;
    els.usbMoveModalSub.textContent = `Mover ${paths.length} elemento${paths.length === 1 ? "" : "s"} dentro de ${active.label}`;
    els.usbMoveFolderList.innerHTML = "";

    folders.forEach((fld) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `inset-row${fld.rel_path === usbState.moveDestRel ? " is-selected" : ""}`;
      const indent = "&nbsp;".repeat((fld.depth || 0) * 4);
      btn.innerHTML = `<div class="inset-row-main"><span class="inset-row-title">${indent}${fld.rel_path ? "📁 " : "💽 "}${escapeHtml(fld.name)}</span></div>`;
      btn.addEventListener("click", () => {
        usbState.moveDestRel = fld.rel_path;
        els.usbMoveFolderList.querySelectorAll(".inset-row").forEach((r) => r.classList.remove("is-selected"));
        btn.classList.add("is-selected");
      });
      els.usbMoveFolderList.appendChild(btn);
    });

    els.usbMoveModal.hidden = false;
  }

  async function confirmMoveEntries() {
    const active = getActiveDrive();
    if (!active || !usbState.moveTargetPaths.length) return;
    releasePreviewAudio();
    clearStatus();
    els.confirmUsbMoveBtn.disabled = true;
    try {
      const resp = await fetch("/api/usb/move", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          root: active.root_path,
          paths: usbState.moveTargetPaths,
          dest_rel: usbState.moveDestRel,
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo mover.");
      els.usbMoveModal.hidden = true;
      usbState.selectedPaths.clear();
      const errMsg = Array.isArray(data.errors) && data.errors.length ? ` (${data.errors.join("; ")})` : "";
      showStatus(`Movidos ${data.moved_count || 0} elemento(s).${errMsg}`, Boolean(errMsg));
      await browseCurrentDirectory();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error moviendo elementos.", true);
    } finally {
      els.confirmUsbMoveBtn.disabled = false;
    }
  }

  async function runOrganizeStrategy(strategy) {
    const active = getActiveDrive();
    if (!active || !strategy) return;

    const labels = {
      renumber: "numerar secuencialmente todas las canciones de esta carpeta (01 - , 02 - ...)",
      by_artist: "mover las canciones a subcarpetas por Artista según sus metadatos reales",
      by_artist_album: "mover las canciones a subcarpetas Artista / Álbum según sus metadatos reales",
      fat32_clean: "limpiar nombres quitando emojis y caracteres especiales para autoestéreos FAT32",
    };
    if (!window.confirm(`¿Deseas ${labels[strategy] || "organizar esta carpeta"}?`)) {
      els.usbOrganizeSelect.value = "";
      return;
    }

    releasePreviewAudio();
    clearStatus();
    try {
      const resp = await fetch("/api/usb/organize", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          root: active.root_path,
          target_rel: usbState.currentRel,
          strategy,
          car_safe: Boolean(els.usbOptCarSafe && els.usbOptCarSafe.checked) || strategy === "fat32_clean",
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo organizar la carpeta.");
      showStatus(`Carpeta organizada (${data.affected || 0} pistas actualizadas).`);
      await browseCurrentDirectory();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error organizando la USB.", true);
    } finally {
      els.usbOrganizeSelect.value = "";
    }
  }

  async function openCopyFromLibraryModal() {
    const active = getActiveDrive();
    if (!active) return;
    usbState.copyLibSelected.clear();
    els.usbCopyLibSearch.value = "";
    els.usbCopyLibCarSafe.checked = Boolean(els.usbOptCarSafe && els.usbOptCarSafe.checked);
    els.usbCopyLibRenumber.checked = Boolean(els.usbOptNumbering && els.usbOptNumbering.checked);
    els.usbCopyLibList.innerHTML = '<div class="usb-entries-empty">Cargando canciones de tu biblioteca...</div>';
    els.usbCopyLibraryModal.hidden = false;

    try {
      const resp = await fetch("/api/library/files?scope=all");
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo cargar la biblioteca.");
      const allItems = Array.isArray(data.items) ? data.items : [];
      usbState.libraryItems = allItems.filter((item) => item.kind === "audio");
      renderCopyLibraryList();
    } catch (err) {
      els.usbCopyLibList.innerHTML = `<div class="usb-entries-empty">${escapeHtml(err instanceof Error ? err.message : "Error")}</div>`;
    }
  }

  function renderCopyLibraryList() {
    const q = els.usbCopyLibSearch.value.trim().toLowerCase();
    const filtered = usbState.libraryItems.filter((item) => {
      if (!q) return true;
      return [item.title, item.artist, item.album, item.filename].join(" ").toLowerCase().includes(q);
    });

    els.usbCopyLibList.innerHTML = "";
    if (!filtered.length) {
      els.usbCopyLibList.innerHTML = '<div class="usb-entries-empty">No se encontraron canciones en tu biblioteca.</div>';
      return;
    }

    filtered.slice(0, 200).forEach((item) => {
      const row = document.createElement("label");
      row.className = "usb-copy-lib-row";
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = usbState.copyLibSelected.has(item.path);
      cb.addEventListener("change", () => {
        if (cb.checked) usbState.copyLibSelected.add(item.path);
        else usbState.copyLibSelected.delete(item.path);
      });

      const info = document.createElement("div");
      info.className = "usb-copy-lib-info";
      info.innerHTML = `<strong>${escapeHtml(item.title || item.filename)}</strong><span>${escapeHtml([item.artist || "Sin artista", item.album || null, item.ext, formatBytes(item.size)].filter(Boolean).join(" · "))}</span>`;

      row.append(cb, info);
      els.usbCopyLibList.appendChild(row);
    });
  }

  async function confirmCopyFromLibrary() {
    const active = getActiveDrive();
    const paths = Array.from(usbState.copyLibSelected);
    if (!active || !paths.length) {
      showStatus("Selecciona al menos una canción de tu biblioteca para copiarla a la USB.", true);
      return;
    }
    clearStatus();
    els.confirmUsbCopyLibBtn.disabled = true;
    els.confirmUsbCopyLibBtn.textContent = "Copiando...";
    try {
      const resp = await fetch("/api/usb/copy-from-library", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          root: active.root_path,
          dest_rel: usbState.currentRel,
          source_paths: paths,
          car_safe: Boolean(els.usbCopyLibCarSafe.checked),
          renumber: Boolean(els.usbCopyLibRenumber.checked),
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudieron copiar las canciones.");
      els.usbCopyLibraryModal.hidden = true;
      showStatus(`✓ ${data.copied_count || paths.length} canciones copiadas directo a la USB.`);
      await browseCurrentDirectory();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error copiando canciones a la USB.", true);
    } finally {
      els.confirmUsbCopyLibBtn.disabled = false;
      els.confirmUsbCopyLibBtn.textContent = "Copiar a la USB";
    }
  }

  function updateFormatBitrateUI() {
    els.usbFormatPills.querySelectorAll("[data-usb-fmt]").forEach((btn) => {
      btn.classList.toggle("is-selected", btn.getAttribute("data-usb-fmt") === usbState.audioFormat);
    });
    const isLossless = usbState.audioFormat === "flac" || usbState.audioFormat === "wav";
    els.usbBitrateBlock.hidden = isLossless;
    els.usbBitratePills.querySelectorAll("[data-usb-br]").forEach((btn) => {
      btn.classList.toggle("is-selected", Number(btn.getAttribute("data-usb-br")) === usbState.audioBitrate);
    });
  }

  async function analyzeUsbUrl(e, overrideMode) {
    if (e) e.preventDefault();
    const url = els.usbUrlInput.value.trim();
    if (!url) {
      showStatus("Pega un enlace para analizarlo antes de grabarlo en la USB.", true);
      return;
    }
    const playlistMode = overrideMode || "auto";
    clearStatus();
    els.usbAnalyzeBtn.disabled = true;
    els.usbAnalyzeBtn.textContent = "Analizando...";
    try {
      const resp = await fetch("/api/info", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ url, playlist_mode: playlistMode }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo analizar el enlace.");
      usbState.analyzedMedia = data;
      usbState.selectedPlaylistIndices.clear();
      if (data.is_playlist && Array.isArray(data.playlist_entries)) {
        data.playlist_entries.forEach((item) => usbState.selectedPlaylistIndices.add(item.index));
      }
      renderAnalyzedMedia();
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error analizando enlace.", true);
    } finally {
      els.usbAnalyzeBtn.disabled = false;
      els.usbAnalyzeBtn.textContent = "Analizar";
    }
  }

  function renderAnalyzedMedia() {
    const media = usbState.analyzedMedia;
    if (!media) {
      els.usbMediaPreview.hidden = true;
      return;
    }
    els.usbMediaThumb.src = media.thumbnail
      ? `/api/thumbnail?url=${encodeURIComponent(media.thumbnail)}`
      : "/static/icon.png";
    els.usbMediaPlatform.textContent = media.platform || "WEB";
    els.usbMediaDuration.textContent = media.is_playlist
      ? `${media.playlist_count || (media.playlist_entries || []).length} pistas`
      : (media.duration_text || "Audio");
    els.usbMediaTitle.textContent = media.playlist_title || media.title || "Enlace listo";
    els.usbMediaUploader.textContent = media.uploader || "";

    const canToggle = Boolean(media.can_toggle_playlist);
    if (els.usbPlaylistScopeBar) {
      els.usbPlaylistScopeBar.hidden = !canToggle;
      if (canToggle && els.usbScopeSingleBtn && els.usbScopePlaylistBtn) {
        els.usbScopeSingleBtn.className = media.is_playlist ? "apple-secondary-pill" : "apple-blue-pill";
        els.usbScopePlaylistBtn.className = media.is_playlist ? "apple-blue-pill" : "apple-secondary-pill";
      }
    }

    const isPl = Boolean(media.is_playlist && Array.isArray(media.playlist_entries) && media.playlist_entries.length);
    els.usbPlaylistPanel.hidden = !isPl;
    if (isPl) {
      els.usbPlaylistSummary.textContent = `Playlist · ${usbState.selectedPlaylistIndices.size} de ${media.playlist_entries.length} seleccionadas`;
      els.usbPlaylistList.innerHTML = "";
      media.playlist_entries.forEach((entry) => {
        const label = document.createElement("label");
        label.className = "usb-pl-item";
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.checked = usbState.selectedPlaylistIndices.has(entry.index);
        cb.addEventListener("change", () => {
          if (cb.checked) usbState.selectedPlaylistIndices.add(entry.index);
          else usbState.selectedPlaylistIndices.delete(entry.index);
          els.usbPlaylistSummary.textContent = `Playlist · ${usbState.selectedPlaylistIndices.size} de ${media.playlist_entries.length} seleccionadas`;
          updateBurnCtaText();
        });
        const span = document.createElement("span");
        span.textContent = `${entry.index}. ${entry.title}${entry.duration_text ? ` (${entry.duration_text})` : ""}`;
        label.append(cb, span);
        els.usbPlaylistList.appendChild(label);
      });
    }

    updateBurnCtaText();
    els.usbMediaPreview.hidden = false;
  }

  function updateBurnCtaText() {
    const media = usbState.analyzedMedia;
    if (!media) return;
    if (media.is_playlist) {
      const cnt = usbState.selectedPlaylistIndices.size;
      els.usbStartBurnBtn.disabled = cnt === 0;
      els.usbStartBurnBtn.textContent = cnt > 0
        ? `Grabar ${cnt} pistas directo en USB (${usbState.audioFormat.toUpperCase()})`
        : "Selecciona al menos 1 pista";
    } else {
      els.usbStartBurnBtn.disabled = false;
      els.usbStartBurnBtn.textContent = `Grabar directo en USB (${usbState.audioFormat.toUpperCase()})`;
    }
  }

  function cleanupBurnStreams() {
    if (usbState.eventSource) {
      usbState.eventSource.close();
      usbState.eventSource = null;
    }
    if (usbState.pollTimer) {
      clearInterval(usbState.pollTimer);
      usbState.pollTimer = null;
    }
  }

  async function startUsbBurn() {
    const active = getActiveDrive();
    const media = usbState.analyzedMedia;
    if (!active) {
      showStatus("Conecta y selecciona una unidad USB primero.", true);
      return;
    }
    if (!media) return;

    const isPl = Boolean(media.is_playlist);
    const playlistItems = isPl
      ? Array.from(usbState.selectedPlaylistIndices).sort((a, b) => a - b)
      : null;
    const playlistUrls = isPl
      ? (media.playlist_entries || [])
          .filter((entry) => usbState.selectedPlaylistIndices.has(entry.index) && entry.url)
          .sort((a, b) => a.index - b.index)
          .map((entry) => ({
            index: entry.index,
            url: entry.url,
            title: entry.title || null,
          }))
      : null;
    if (isPl && (!playlistItems || playlistItems.length === 0)) {
      showStatus("Selecciona al menos 1 pista de la playlist.", true);
      return;
    }

    clearStatus();
    cleanupBurnStreams();
    els.usbStartBurnBtn.disabled = true;

    try {
      const resp = await fetch("/api/downloads", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          url: media.url || els.usbUrlInput.value.trim(),
          mode: "audio",
          audio_format: usbState.audioFormat,
          audio_bitrate: usbState.audioBitrate,
          embed_metadata: Boolean(els.usbOptEmbedMeta.checked),
          title_hint: media.playlist_title || media.title || null,
          is_playlist: isPl,
          playlist_items: playlistItems,
          playlist_urls: playlistUrls && playlistUrls.length ? playlistUrls : null,
          usb_drive_root: active.root_path,
          usb_target_rel: usbState.currentRel,
          usb_car_safe: Boolean(els.usbOptCarSafe.checked),
          usb_numbering: Boolean(els.usbOptNumbering.checked),
          usb_create_playlist_folder: Boolean(els.usbCreatePlFolder.checked),
        }),
      });
      const job = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(job.detail || "No se pudo iniciar la grabación directa a USB.");
      usbState.activeJobId = job.job_id;
      els.usbProgressCard.hidden = false;
      renderBurnJob(job);
      subscribeBurnJob(job.job_id);
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error iniciando grabación USB.", true);
      els.usbStartBurnBtn.disabled = false;
    }
  }

  function subscribeBurnJob(jobId) {
    if (typeof EventSource !== "undefined") {
      const es = new EventSource(`/api/downloads/${jobId}/events`);
      usbState.eventSource = es;
      es.onmessage = (ev) => {
        try {
          renderBurnJob(JSON.parse(ev.data));
        } catch {}
      };
      es.onerror = () => {
        es.close();
        usbState.eventSource = null;
        startBurnPollFallback(jobId);
      };
    } else {
      startBurnPollFallback(jobId);
    }
  }

  function startBurnPollFallback(jobId) {
    if (usbState.pollTimer) return;
    usbState.pollTimer = setInterval(async () => {
      try {
        const resp = await fetch(`/api/downloads/${jobId}`);
        if (!resp.ok) return;
        renderBurnJob(await resp.json());
      } catch {}
    }, 1000);
  }

  function renderBurnJob(job) {
    if (!job || job.job_id !== usbState.activeJobId) return;
    const pct = Math.max(0, Math.min(100, Number(job.percent || 0)));
    els.usbProgressTitle.textContent = job.title || "Grabando en USB...";
    els.usbProgressPercent.textContent = `${pct.toFixed(0)}%`;
    els.usbProgressFill.style.width = `${pct}%`;
    els.usbProgressStage.textContent = job.stage || "Procesando...";

    if (job.status === "completed" || job.status === "error" || job.status === "cancelled") {
      cleanupBurnStreams();
      els.usbStartBurnBtn.disabled = false;
      if (job.status === "completed") {
        showStatus(`✓ ${job.stage || "Grabado en la USB con metadatos reales."} Sin copias en tu PC.`);
        els.usbMediaPreview.hidden = true;
        usbState.analyzedMedia = null;
        els.usbUrlInput.value = "";
        setTimeout(() => { els.usbProgressCard.hidden = true; }, 1600);
        browseCurrentDirectory();
      } else if (job.status === "error") {
        showStatus(job.error || "Falló la grabación directa en la USB.", true);
        els.usbProgressCard.hidden = true;
      } else {
        showStatus("Grabación USB cancelada.");
        els.usbProgressCard.hidden = true;
      }
    }
  }

  async function ejectActiveDrive() {
    const active = getActiveDrive();
    if (!active) return;
    releasePreviewAudio();
    clearStatus();
    els.usbEjectBtn.disabled = true;
    els.usbEjectBtn.textContent = "Expulsando...";
    try {
      const resp = await fetch("/api/usb/eject", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ root: active.root_path }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo expulsar la USB.");
      showStatus(data.message || "USB expulsada con seguridad.");
      usbState.selectedRoot = null;
      await refreshDrives({ keepSelection: false, browseAfter: true });
    } catch (err) {
      showStatus(err instanceof Error ? err.message : "Error al expulsar la USB.", true);
    } finally {
      els.usbEjectBtn.textContent = "Expulsar USB";
      els.usbEjectBtn.disabled = !getActiveDrive();
    }
  }

  function escapeHtml(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  // Event bindings
  els.usbRefreshDrivesBtn.addEventListener("click", () => {
    clearStatus();
    refreshDrives();
  });

  els.usbOpenFolderBtn.addEventListener("click", () => {
    const target = usbState.currentPath || usbState.selectedRoot;
    if (!target) return;
    fetch("/api/system/open-folder", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: target }),
    }).catch(() => {});
  });

  els.usbEjectBtn.addEventListener("click", ejectActiveDrive);
  els.usbAnalyzeForm.addEventListener("submit", analyzeUsbUrl);

  els.usbPasteBtn.addEventListener("click", async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text && text.trim()) {
        els.usbUrlInput.value = text.trim();
        analyzeUsbUrl();
      }
    } catch {
      els.usbUrlInput.focus();
    }
  });

  els.usbClearAnalyzedBtn.addEventListener("click", () => {
    usbState.analyzedMedia = null;
    usbState.selectedPlaylistIndices.clear();
    if (els.usbPlaylistScopeBar) els.usbPlaylistScopeBar.hidden = true;
    els.usbMediaPreview.hidden = true;
  });

  if (els.usbScopeSingleBtn) {
    els.usbScopeSingleBtn.addEventListener("click", () => analyzeUsbUrl(null, "single"));
  }
  if (els.usbScopePlaylistBtn) {
    els.usbScopePlaylistBtn.addEventListener("click", () => analyzeUsbUrl(null, "playlist"));
  }

  els.usbPlSelectAllBtn.addEventListener("click", () => {
    const entries = (usbState.analyzedMedia && usbState.analyzedMedia.playlist_entries) || [];
    entries.forEach((e) => usbState.selectedPlaylistIndices.add(e.index));
    renderAnalyzedMedia();
  });

  els.usbPlSelectNoneBtn.addEventListener("click", () => {
    usbState.selectedPlaylistIndices.clear();
    renderAnalyzedMedia();
  });

  els.usbFormatPills.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-usb-fmt]");
    if (!btn) return;
    usbState.audioFormat = btn.getAttribute("data-usb-fmt");
    updateFormatBitrateUI();
    updateBurnCtaText();
  });

  els.usbBitratePills.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-usb-br]");
    if (!btn) return;
    usbState.audioBitrate = Number(btn.getAttribute("data-usb-br")) || 192;
    updateFormatBitrateUI();
  });

  els.usbOptCarSafe.addEventListener("change", () => {
    if (els.usbOptCarSafe.checked && usbState.audioFormat !== "mp3") {
      usbState.audioFormat = "mp3";
      updateFormatBitrateUI();
      updateBurnCtaText();
    }
  });

  els.usbStartBurnBtn.addEventListener("click", startUsbBurn);
  els.usbCancelBurnBtn.addEventListener("click", () => {
    if (!usbState.activeJobId) return;
    fetch(`/api/downloads/${usbState.activeJobId}/cancel`, { method: "POST" }).catch(() => {});
  });

  els.usbSearchInput.addEventListener("input", () => {
    usbState.searchQuery = els.usbSearchInput.value || "";
    renderEntriesList();
  });

  els.usbNewFolderBtn.addEventListener("click", createNewFolder);
  els.usbOrganizeSelect.addEventListener("change", () => {
    const strategy = els.usbOrganizeSelect.value;
    if (strategy) runOrganizeStrategy(strategy);
  });

  els.usbSelectAllCheck.addEventListener("change", () => {
    const data = usbState.browseData;
    if (!data) return;
    const allPaths = [
      ...(data.folders || []).map((f) => f.path),
      ...(data.files || []).map((f) => f.path),
    ];
    if (els.usbSelectAllCheck.checked) {
      allPaths.forEach((p) => usbState.selectedPaths.add(p));
    } else {
      usbState.selectedPaths.clear();
    }
    renderEntriesList();
    renderSelectionBar();
  });

  els.usbBatchTagBtn.addEventListener("click", openUsbBatchMetadataEditor);
  els.usbBatchMoveBtn.addEventListener("click", () => openMoveModal(Array.from(usbState.selectedPaths)));
  els.usbBatchDeleteBtn.addEventListener("click", () => confirmDeleteEntries(Array.from(usbState.selectedPaths)));

  els.closeUsbMoveModalBtn.addEventListener("click", () => { els.usbMoveModal.hidden = true; });
  els.cancelUsbMoveBtn.addEventListener("click", () => { els.usbMoveModal.hidden = true; });
  els.confirmUsbMoveBtn.addEventListener("click", confirmMoveEntries);
  els.usbMoveModal.addEventListener("click", (e) => {
    if (e.target === els.usbMoveModal) els.usbMoveModal.hidden = true;
  });

  els.usbOpenCopyLibraryBtn.addEventListener("click", openCopyFromLibraryModal);
  els.closeUsbCopyLibBtn.addEventListener("click", () => { els.usbCopyLibraryModal.hidden = true; });
  els.cancelUsbCopyLibBtn.addEventListener("click", () => { els.usbCopyLibraryModal.hidden = true; });
  els.usbCopyLibSearch.addEventListener("input", renderCopyLibraryList);
  els.usbCopyLibSelectAllBtn.addEventListener("click", () => {
    usbState.libraryItems.forEach((item) => usbState.copyLibSelected.add(item.path));
    renderCopyLibraryList();
  });
  els.confirmUsbCopyLibBtn.addEventListener("click", confirmCopyFromLibrary);
  els.usbCopyLibraryModal.addEventListener("click", (e) => {
    if (e.target === els.usbCopyLibraryModal) els.usbCopyLibraryModal.hidden = true;
  });

  // Preview audio player events
  els.usbPreviewPlayBtn.addEventListener("click", () => {
    const audio = els.usbPreviewAudio;
    if (!audio) return;
    if (audio.paused) audio.play().catch(() => {});
    else audio.pause();
  });
  els.usbPreviewCloseBtn.addEventListener("click", releasePreviewAudio);
  els.usbPreviewAudio.addEventListener("play", () => { els.usbPreviewPlayBtn.textContent = "Pausar"; });
  els.usbPreviewAudio.addEventListener("pause", () => { els.usbPreviewPlayBtn.textContent = "Reproducir"; });
  els.usbPreviewAudio.addEventListener("ended", () => { els.usbPreviewPlayBtn.textContent = "Reproducir"; });
  els.usbPreviewAudio.addEventListener("timeupdate", () => {
    const cur = els.usbPreviewAudio.currentTime || 0;
    const dur = els.usbPreviewAudio.duration || 0;
    if (dur > 0) {
      els.usbPreviewSeek.value = String(Math.round((cur / dur) * 100));
    }
    els.usbPreviewTime.textContent = `${formatDuration(cur) || "0:00"} / ${formatDuration(dur) || "0:00"}`;
  });
  els.usbPreviewSeek.addEventListener("input", () => {
    const dur = els.usbPreviewAudio.duration || 0;
    if (dur > 0) {
      els.usbPreviewAudio.currentTime = (Number(els.usbPreviewSeek.value) / 100) * dur;
    }
  });

  updateFormatBitrateUI();

  window.ExclaimUSB = {
    setDesktopReady(ready) {
      const next = Boolean(ready);
      const changed = next && !usbState.desktopReady;
      usbState.desktopReady = next;
      if (changed) {
        refreshDrives();
      }
    },
    onViewActivated() {
      usbState.desktopReady = true;
      refreshDrives();
    },
    refreshDrives,
  };

  if (els.sidebarUsbBtn && !els.sidebarUsbBtn.hidden) {
    usbState.desktopReady = true;
    refreshDrives();
  }
})();
