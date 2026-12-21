(() => {
  "use strict";

  const PREFS_KEY = "exclaim_player_prefs_v1";
  const FAVORITES_KEY = "exclaim_player_favorites_v1";
  const PLAY_STATS_KEY = "exclaim_play_stats_v1";
  const EQ_FREQS = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
  const EQ_LABELS = ["32", "64", "125", "250", "500", "1K", "2K", "4K", "8K", "16K"];

  const EQ_PRESETS = {
    flat: { name: "Plano", preamp: 0, gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
    bass_boost: { name: "Graves Potentes", preamp: -2, gains: [6.5, 5.5, 4, 2, 0, 0, 0, 0.5, 1, 1] },
    sub_bass: { name: "Sub-Bass", preamp: -3, gains: [8, 6.5, 3.5, 1, 0, 0, 0, 0, 0.5, 0.5] },
    treble_clarity: { name: "Agudos y Claridad", preamp: -1.5, gains: [0, 0, -1, 0, 1, 2.5, 4, 5.5, 6, 5.5] },
    vocal: { name: "Vocal", preamp: -1, gains: [-2, -1.5, -0.5, 1, 3.5, 4.5, 3.5, 2, 0.5, 0] },
    pop: { name: "Pop", preamp: -1.5, gains: [-1, 1.5, 3.5, 3, 1, -0.5, 1.5, 3, 3.5, 2.5] },
    rock: { name: "Rock", preamp: -2, gains: [4.5, 3.5, 1.5, -1, -1.5, 0.5, 2.5, 4, 4.5, 4] },
    electronic: { name: "Electrónica", preamp: -2, gains: [5.5, 4.5, 1.5, -1, -1.5, 0.5, 2.5, 4, 5, 5.5] },
    acoustic: { name: "Acústico", preamp: -1, gains: [3, 2, 1, 0.5, 1.5, 1.5, 2.5, 3, 2.5, 1.5] },
    podcast: { name: "Podcast / Voz", preamp: -1, gains: [-5, -3.5, -1.5, 1, 3.5, 4.5, 4, 2.5, 0, -1] },
    late_night: { name: "Noche", preamp: 0, gains: [-3, -1.5, 0, 1.5, 2.5, 2.5, 2, 1.5, -1, -2] },
    custom: { name: "Personalizado", preamp: 0, gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  };

  const SPEED_STEPS = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
  const SLEEP_STEPS = [0, 15, 30, 45, 60];

  const DEFAULT_PREFS = {
    eqEnabled: true,
    eqLimiter: true,
    eqPreset: "flat",
    eqPreamp: 0,
    eqBalance: 0,
    eqGains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    accentColor: "#ff2d55",
    nowPlayingTheme: "glass",
    dynamicColor: false,
    fadeEnabled: true,
    fadeDurationMs: 450,
    visualizerStyle: "bars",
    ambientBg: true,
    autoAdvance: true,
    miniPlayerEnabled: true,
    videoFit: "contain",
    volume: 1,
    speed: 1,
    libraryScope: "all",
    sortBy: "recent",
  };

  function loadPrefs() {
    try {
      const raw = JSON.parse(localStorage.getItem(PREFS_KEY) || "{}");
      const merged = Object.assign({}, DEFAULT_PREFS, raw);
      if (!Array.isArray(merged.eqGains) || merged.eqGains.length !== EQ_FREQS.length) {
        merged.eqGains = DEFAULT_PREFS.eqGains.slice();
      }
      return merged;
    } catch {
      return Object.assign({}, DEFAULT_PREFS, { eqGains: DEFAULT_PREFS.eqGains.slice() });
    }
  }

  function loadFavorites() {
    try {
      const arr = JSON.parse(localStorage.getItem(FAVORITES_KEY) || "[]");
      return new Set(Array.isArray(arr) ? arr : []);
    } catch {
      return new Set();
    }
  }

  function loadPlayStats() {
    try {
      const raw = JSON.parse(localStorage.getItem(PLAY_STATS_KEY) || "{}");
      return raw && typeof raw === "object" ? raw : {};
    } catch {
      return {};
    }
  }

  const VIDEO_FIT_MODES = [
    { key: "contain", label: "Ajustar", fit: "contain", scale: 1 },
    { key: "cover", label: "Rellenar", fit: "cover", scale: 1 },
    { key: "fill", label: "Estirar", fit: "fill", scale: 1 },
    { key: "ratio169", label: "16:9", fit: "cover", scale: 1.04 },
    { key: "zoom", label: "Zoom 1.25×", fit: "contain", scale: 1.25 },
  ];

  const pState = {
    prefs: loadPrefs(),
    favorites: loadFavorites(),
    playStats: loadPlayStats(),
    library: [],
    playlists: [],
    queue: [],
    queueIndex: -1,
    currentTrack: null,
    songsFilter: "all", // all | favorites
    currentFolderPath: "",
    selectedAlbumKey: null,
    selectedArtistKey: null,
    selectedGenreKey: null,
    searchQuery: "",
    activeSubtab: "home", // home | songs | videos | albums | artists | playlists | folders | genres | eq | customize
    selectedPlaylistId: null,
    nowPlayingOpen: false,
    nowPlayingContext: "Reproduciendo ahora",
    searchDrawerOpen: false,
    importDrawerOpen: false,
    actionSheetItem: null,
    videoBrightness: 1,
    videoLocked: false,
    videoHudTimer: null,
    videoBrightHudTimer: null,
    videoVolHudTimer: null,
    videoCues: [],
    videoSubMode: "off", // off | track | live
    videoSubSize: "md",
    liveRecog: null,
    shuffle: false,
    repeat: "off",
    muted: false,
    seeking: false,
    loopA: null,
    loopB: null,
    sleepRemainingSec: 0,
    sleepMode: "off",
    sleepInterval: null,
    activeView: "download",
    mediaPermissionGranted: true,
    coverBustMap: new Map(),

    // Lyrics
    lyricsOpen: false,
    lyricsRaw: "",
    lyricsLines: [], // [{time, text}]
    lyricsSynced: false,
    activeLyricIdx: -1,

    // Web Audio API
    audioCtx: null,
    audioSource: null,
    videoSource: null,
    preampNode: null,
    eqNodes: [],
    limiterNode: null,
    balanceNode: null,
    fadeGainNode: null,
    analyserNode: null,
    visRaf: null,
    pauseTimer: null,
    lastNativeSyncSec: 0,

    // Modals
    metaTargetItem: null,
    metaBatchItems: null,
    metaCoverBase64: null,
    metaOpenTagOnImport: false,
    addToPlTrackPath: null,
  };

  const els = {
    viewPlayer: document.getElementById("viewPlayer"),
    nowPlayingSheet: document.getElementById("nowPlayingSheet"),
    npSheetBackdrop: document.getElementById("npSheetBackdrop"),
    npDragZone: document.getElementById("npDragZone"),
    npCloseBtn: document.getElementById("npCloseBtn"),
    npContextLabel: document.getElementById("npContextLabel"),
    nativeAudioEl: document.getElementById("nativeAudioEl"),
    nativeVideoEl: document.getElementById("nativeVideoEl"),
    playerStageCard: document.getElementById("playerStageCard"),
    playerAmbientBg: document.getElementById("playerAmbientBg"),
    videoStage: document.getElementById("videoStage"),
    audioStage: document.getElementById("audioStage"),
    videoGestureLayer: document.getElementById("videoGestureLayer"),
    videoBrightHud: document.getElementById("videoBrightHud"),
    videoBrightBar: document.getElementById("videoBrightBar"),
    videoBrightVal: document.getElementById("videoBrightVal"),
    videoVolHud: document.getElementById("videoVolHud"),
    videoVolBar: document.getElementById("videoVolBar"),
    videoVolVal: document.getElementById("videoVolVal"),
    videoSeekHud: document.getElementById("videoSeekHud"),
    videoDblLeft: document.getElementById("videoDblLeft"),
    videoDblRight: document.getElementById("videoDblRight"),
    videoSubtitleOverlay: document.getElementById("videoSubtitleOverlay"),
    videoSubtitleText: document.getElementById("videoSubtitleText"),
    videoUnlockBtn: document.getElementById("videoUnlockBtn"),
    videoTopHud: document.getElementById("videoTopHud"),
    videoHudTitle: document.getElementById("videoHudTitle"),
    videoLockBtn: document.getElementById("videoLockBtn"),
    videoCcBtn: document.getElementById("videoCcBtn"),
    videoFitBtn: document.getElementById("videoFitBtn"),
    videoHudSpeedBtn: document.getElementById("videoHudSpeedBtn"),
    videoUpNextToggleBtn: document.getElementById("videoUpNextToggleBtn"),
    pipBtn: document.getElementById("pipBtn"),
    videoFullscreenBtn: document.getElementById("videoFullscreenBtn"),
    videoBottomHud: document.getElementById("videoBottomHud"),
    videoHudCurTime: document.getElementById("videoHudCurTime"),
    videoHudSeek: document.getElementById("videoHudSeek"),
    videoHudDurTime: document.getElementById("videoHudDurTime"),
    videoHudBrightTag: document.getElementById("videoHudBrightTag"),
    videoHudVolTag: document.getElementById("videoHudVolTag"),
    videoHudPrevBtn: document.getElementById("videoHudPrevBtn"),
    videoHudBack10Btn: document.getElementById("videoHudBack10Btn"),
    videoHudPlayBtn: document.getElementById("videoHudPlayBtn"),
    videoHudFwd10Btn: document.getElementById("videoHudFwd10Btn"),
    videoHudNextBtn: document.getElementById("videoHudNextBtn"),
    videoSubPopover: document.getElementById("videoSubPopover"),
    closeVideoSubPopBtn: document.getElementById("closeVideoSubPopBtn"),
    videoLiveCcBtn: document.getElementById("videoLiveCcBtn"),
    videoSubLangSelect: document.getElementById("videoSubLangSelect"),
    videoGenAiSubBtn: document.getElementById("videoGenAiSubBtn"),
    videoLoadSubInput: document.getElementById("videoLoadSubInput"),
    videoOffSubBtn: document.getElementById("videoOffSubBtn"),
    videoSubSizePills: document.getElementById("videoSubSizePills"),
    videoSubStatus: document.getElementById("videoSubStatus"),
    videoUpNextDrawer: document.getElementById("videoUpNextDrawer"),
    videoUpNextCount: document.getElementById("videoUpNextCount"),
    closeVideoUpNextBtn: document.getElementById("closeVideoUpNextBtn"),
    videoUpNextList: document.getElementById("videoUpNextList"),
    trackInfoThumb: document.getElementById("trackInfoThumb"),
    trackInfoFallback: document.getElementById("trackInfoFallback"),
    trackInfoChips: document.getElementById("trackInfoChips"),
    playerArtFrame: document.getElementById("playerArtFrame"),
    playerArtwork: document.getElementById("playerArtwork"),
    playerArtFallback: document.getElementById("playerArtFallback"),
    playerFormatPill: document.getElementById("playerFormatPill"),
    playerEqBadge: document.getElementById("playerEqBadge"),
    sleepTimerBadge: document.getElementById("sleepTimerBadge"),
    abLoopBadge: document.getElementById("abLoopBadge"),
    playerNowTitle: document.getElementById("playerNowTitle"),
    playerNowSub: document.getElementById("playerNowSub"),
    playerVisualizer: document.getElementById("playerVisualizer"),
    playerSeek: document.getElementById("playerSeek"),
    playerCurrentTime: document.getElementById("playerCurrentTime"),
    playerDuration: document.getElementById("playerDuration"),
    playerShuffleBtn: document.getElementById("playerShuffleBtn"),
    playerPrevBtn: document.getElementById("playerPrevBtn"),
    playerBack10Btn: document.getElementById("playerBack10Btn"),
    playerPlayBtn: document.getElementById("playerPlayBtn"),
    playerFwd10Btn: document.getElementById("playerFwd10Btn"),
    playerNextBtn: document.getElementById("playerNextBtn"),
    playerRepeatBtn: document.getElementById("playerRepeatBtn"),
    playerMuteBtn: document.getElementById("playerMuteBtn"),
    playerVolume: document.getElementById("playerVolume"),
    playerFavBtn: document.getElementById("playerFavBtn"),
    playerLyricsBtn: document.getElementById("playerLyricsBtn"),
    playerSpeedBtn: document.getElementById("playerSpeedBtn"),
    playerSleepBtn: document.getElementById("playerSleepBtn"),
    playerAbBtn: document.getElementById("playerAbBtn"),
    playerQueueBtn: document.getElementById("playerQueueBtn"),
    playerTrackInfoBtn: document.getElementById("playerTrackInfoBtn"),
    playerTagCurrentBtn: document.getElementById("playerTagCurrentBtn"),

    playerLyricsPane: document.getElementById("playerLyricsPane"),
    lyricsStatus: document.getElementById("lyricsStatus"),
    lyricsAutoBtn: document.getElementById("lyricsAutoBtn"),
    lyricsEditBtn: document.getElementById("lyricsEditBtn"),
    lyricsLinesBox: document.getElementById("lyricsLinesBox"),

    playerNavStrip: document.getElementById("playerNavStrip"),
    playerSearchToggleBtn: document.getElementById("playerSearchToggleBtn"),
    playerImportToggleBtn: document.getElementById("playerImportToggleBtn"),
    playerCollapsibleSearch: document.getElementById("playerCollapsibleSearch"),
    playerCollapsibleImport: document.getElementById("playerCollapsibleImport"),
    playerSearchCloseBtn: document.getElementById("playerSearchCloseBtn"),

    librarySearchInput: document.getElementById("librarySearchInput"),
    librarySortSelect: document.getElementById("librarySortSelect"),
    refreshLibraryBtn: document.getElementById("refreshLibraryBtn"),
    libraryScopeBtn: document.getElementById("libraryScopeBtn"),
    addScanFolderBtn: document.getElementById("addScanFolderBtn"),
    importMediaBtn: document.getElementById("importMediaBtn"),
    tagExternalBtn: document.getElementById("tagExternalBtn"),
    importMediaInput: document.getElementById("importMediaInput"),
    androidMediaPermBanner: document.getElementById("androidMediaPermBanner"),
    grantAndroidPermBtn: document.getElementById("grantAndroidPermBtn"),

    homeGreetingTitle: document.getElementById("homeGreetingTitle"),
    homeGreetingSub: document.getElementById("homeGreetingSub"),
    homeSearchResultsSection: document.getElementById("homeSearchResultsSection"),
    homeSearchResultsList: document.getElementById("homeSearchResultsList"),
    homeQuickShuffle: document.getElementById("homeQuickShuffle"),
    homeQuickFavorites: document.getElementById("homeQuickFavorites"),
    homeQuickMostPlayed: document.getElementById("homeQuickMostPlayed"),
    homeQuickRecentAdded: document.getElementById("homeQuickRecentAdded"),
    homeQuickShuffleCount: document.getElementById("homeQuickShuffleCount"),
    homeQuickFavCount: document.getElementById("homeQuickFavCount"),
    homeQuickMostCount: document.getElementById("homeQuickMostCount"),
    homeQuickRecentCount: document.getElementById("homeQuickRecentCount"),
    homeRecentPlayedSection: document.getElementById("homeRecentPlayedSection"),
    homeRecentPlayedCarousel: document.getElementById("homeRecentPlayedCarousel"),
    homeRecentAddedSection: document.getElementById("homeRecentAddedSection"),
    homeRecentAddedCarousel: document.getElementById("homeRecentAddedCarousel"),
    homeVideosSection: document.getElementById("homeVideosSection"),
    homeVideosCarousel: document.getElementById("homeVideosCarousel"),
    homeAlbumsSection: document.getElementById("homeAlbumsSection"),
    homeAlbumsCarousel: document.getElementById("homeAlbumsCarousel"),
    homeArtistsSection: document.getElementById("homeArtistsSection"),
    homeArtistsCarousel: document.getElementById("homeArtistsCarousel"),
    homeEmptyState: document.getElementById("homeEmptyState"),
    homeEmptyImportBtn: document.getElementById("homeEmptyImportBtn"),
    homeEmptyDownloadBtn: document.getElementById("homeEmptyDownloadBtn"),

    songsCountLabel: document.getElementById("songsCountLabel"),
    songsFilterPills: document.getElementById("songsFilterPills"),
    playSongsAllBtn: document.getElementById("playSongsAllBtn"),
    playSongsShuffleBtn: document.getElementById("playSongsShuffleBtn"),

    videosCountLabel: document.getElementById("videosCountLabel"),
    playVideosAllBtn: document.getElementById("playVideosAllBtn"),
    playVideosShuffleBtn: document.getElementById("playVideosShuffleBtn"),
    videosCinemaGrid: document.getElementById("videosCinemaGrid"),
    videosEmptyState: document.getElementById("videosEmptyState"),

    folderBrowserView: document.getElementById("folderBrowserView"),
    folderBreadcrumbs: document.getElementById("folderBreadcrumbs"),
    playFolderAllBtn: document.getElementById("playFolderAllBtn"),
    playFolderShuffleBtn: document.getElementById("playFolderShuffleBtn"),
    batchTagFolderBtn: document.getElementById("batchTagFolderBtn"),
    folderCardsGrid: document.getElementById("folderCardsGrid"),
    folderTracksGroup: document.getElementById("folderTracksGroup"),
    folderTracksList: document.getElementById("folderTracksList"),
    foldersEmptyState: document.getElementById("foldersEmptyState"),

    albumsBrowserView: document.getElementById("albumsBrowserView"),
    albumsCardsGrid: document.getElementById("albumsCardsGrid"),
    albumDetailView: document.getElementById("albumDetailView"),
    albumHeroBg: document.getElementById("albumHeroBg"),
    albumHeroImg: document.getElementById("albumHeroImg"),
    albumHeroFallback: document.getElementById("albumHeroFallback"),
    albumBackBtn: document.getElementById("albumBackBtn"),
    albumDetailTitle: document.getElementById("albumDetailTitle"),
    albumDetailSub: document.getElementById("albumDetailSub"),
    playAlbumAllBtn: document.getElementById("playAlbumAllBtn"),
    playAlbumShuffleBtn: document.getElementById("playAlbumShuffleBtn"),
    batchTagAlbumBtn: document.getElementById("batchTagAlbumBtn"),
    albumTracksGroup: document.getElementById("albumTracksGroup"),
    albumTracksList: document.getElementById("albumTracksList"),
    albumsEmptyState: document.getElementById("albumsEmptyState"),

    artistsBrowserView: document.getElementById("artistsBrowserView"),
    artistsCardsGrid: document.getElementById("artistsCardsGrid"),
    artistDetailView: document.getElementById("artistDetailView"),
    artistHeroBg: document.getElementById("artistHeroBg"),
    artistHeroImg: document.getElementById("artistHeroImg"),
    artistHeroFallback: document.getElementById("artistHeroFallback"),
    artistBackBtn: document.getElementById("artistBackBtn"),
    artistDetailTitle: document.getElementById("artistDetailTitle"),
    artistDetailSub: document.getElementById("artistDetailSub"),
    playArtistAllBtn: document.getElementById("playArtistAllBtn"),
    playArtistShuffleBtn: document.getElementById("playArtistShuffleBtn"),
    artistTracksList: document.getElementById("artistTracksList"),
    artistsEmptyState: document.getElementById("artistsEmptyState"),

    genresBrowserView: document.getElementById("genresBrowserView"),
    genresCardsGrid: document.getElementById("genresCardsGrid"),
    genreDetailView: document.getElementById("genreDetailView"),
    genreHeroBg: document.getElementById("genreHeroBg"),
    genreBackBtn: document.getElementById("genreBackBtn"),
    genreDetailTitle: document.getElementById("genreDetailTitle"),
    genreDetailSub: document.getElementById("genreDetailSub"),
    playGenreAllBtn: document.getElementById("playGenreAllBtn"),
    playGenreShuffleBtn: document.getElementById("playGenreShuffleBtn"),
    genreTracksList: document.getElementById("genreTracksList"),
    genresEmptyState: document.getElementById("genresEmptyState"),

    libraryListGroup: document.getElementById("libraryListGroup"),
    libraryList: document.getElementById("libraryList"),
    libraryEmptyState: document.getElementById("libraryEmptyState"),

    smartPlaylistsGrid: document.getElementById("smartPlaylistsGrid"),
    listeningStatsSummary: document.getElementById("listeningStatsSummary"),
    createPlaylistForm: document.getElementById("createPlaylistForm"),
    newPlaylistName: document.getElementById("newPlaylistName"),
    newPlaylistKind: document.getElementById("newPlaylistKind"),
    createPlaylistBtn: document.getElementById("createPlaylistBtn"),
    importM3uBtn: document.getElementById("importM3uBtn"),
    importM3uInput: document.getElementById("importM3uInput"),
    customPlaylistsSection: document.getElementById("customPlaylistsSection"),
    customPlaylistsList: document.getElementById("customPlaylistsList"),
    playlistDetailView: document.getElementById("playlistDetailView"),
    playlistHeroBg: document.getElementById("playlistHeroBg"),
    playlistHeroArt: document.getElementById("playlistHeroArt"),
    playlistDetailTitle: document.getElementById("playlistDetailTitle"),
    playlistDetailSub: document.getElementById("playlistDetailSub"),
    playPlaylistAllBtn: document.getElementById("playPlaylistAllBtn"),
    playPlaylistShuffleBtn: document.getElementById("playPlaylistShuffleBtn"),
    exportPlaylistM3uBtn: document.getElementById("exportPlaylistM3uBtn"),
    renamePlaylistBtn: document.getElementById("renamePlaylistBtn"),
    deletePlaylistBtn: document.getElementById("deletePlaylistBtn"),
    playlistDetailItems: document.getElementById("playlistDetailItems"),
    folderCollectionsSection: document.getElementById("folderCollectionsSection"),
    folderCollectionsList: document.getElementById("folderCollectionsList"),

    eqEnabledSwitch: document.getElementById("eqEnabledSwitch"),
    eqLimiterSwitch: document.getElementById("eqLimiterSwitch"),
    eqResetBtn: document.getElementById("eqResetBtn"),
    eqPresetsRow: document.getElementById("eqPresetsRow"),
    eqPreampSlider: document.getElementById("eqPreampSlider"),
    eqPreampVal: document.getElementById("eqPreampVal"),
    eqBalanceSlider: document.getElementById("eqBalanceSlider"),
    eqBalanceVal: document.getElementById("eqBalanceVal"),
    eqBandsGrid: document.getElementById("eqBandsGrid"),
    eqGuideCard: document.getElementById("eqGuideCard"),
    eqQuickTweaks: document.getElementById("eqQuickTweaks"),

    nowPlayingThemePills: document.getElementById("nowPlayingThemePills"),
    playerAccentSwatches: document.getElementById("playerAccentSwatches"),
    visualizerStylePills: document.getElementById("visualizerStylePills"),
    prefDynamicColor: document.getElementById("prefDynamicColor"),
    prefAmoledMode: document.getElementById("prefAmoledMode"),
    prefFadeSwitch: document.getElementById("prefFadeSwitch"),
    prefFadeMsSelect: document.getElementById("prefFadeMsSelect"),
    prefAmbientBg: document.getElementById("prefAmbientBg"),
    prefAutoAdvance: document.getElementById("prefAutoAdvance"),
    prefMiniPlayer: document.getElementById("prefMiniPlayer"),

    miniPlayer: document.getElementById("miniPlayer"),
    miniPlayerProgress: document.getElementById("miniPlayerProgress"),
    miniPlayerOpenBtn: document.getElementById("miniPlayerOpenBtn"),
    miniPlayerThumb: document.getElementById("miniPlayerThumb"),
    miniPlayerFallback: document.getElementById("miniPlayerFallback"),
    miniPlayerTitle: document.getElementById("miniPlayerTitle"),
    miniPlayerSub: document.getElementById("miniPlayerSub"),
    miniPlayerPlayBtn: document.getElementById("miniPlayerPlayBtn"),
    miniPlayerNextBtn: document.getElementById("miniPlayerNextBtn"),
    miniPlayerExpandBtn: document.getElementById("miniPlayerExpandBtn"),

    trackActionSheet: document.getElementById("trackActionSheet"),
    tasThumb: document.getElementById("tasThumb"),
    tasFallback: document.getElementById("tasFallback"),
    tasTitle: document.getElementById("tasTitle"),
    tasSub: document.getElementById("tasSub"),
    closeTasBtn: document.getElementById("closeTasBtn"),
    tasActionsList: document.getElementById("tasActionsList"),

    metadataModal: document.getElementById("metadataModal"),
    metaModalTitle: document.getElementById("metaModalTitle"),
    metaTargetFileName: document.getElementById("metaTargetFileName"),
    closeMetadataModalBtn: document.getElementById("closeMetadataModalBtn"),
    metaAutoQuery: document.getElementById("metaAutoQuery"),
    metaAutoSearchBtn: document.getElementById("metaAutoSearchBtn"),
    metaAutoResults: document.getElementById("metaAutoResults"),
    metaCoverPreview: document.getElementById("metaCoverPreview"),
    metaCoverEmpty: document.getElementById("metaCoverEmpty"),
    metaCoverFileInput: document.getElementById("metaCoverFileInput"),
    metaTitle: document.getElementById("metaTitle"),
    metaArtist: document.getElementById("metaArtist"),
    metaAlbum: document.getElementById("metaAlbum"),
    metaYear: document.getElementById("metaYear"),
    metaTrack: document.getElementById("metaTrack"),
    metaGenre: document.getElementById("metaGenre"),
    metaCoverUrl: document.getElementById("metaCoverUrl"),
    metaStatusMsg: document.getElementById("metaStatusMsg"),
    metaPickOtherFileBtn: document.getElementById("metaPickOtherFileBtn"),
    metaApplyBtn: document.getElementById("metaApplyBtn"),

    queueModal: document.getElementById("queueModal"),
    queueModalTitle: document.getElementById("queueModalTitle"),
    queueCountSub: document.getElementById("queueCountSub"),
    closeQueueModalBtn: document.getElementById("closeQueueModalBtn"),
    queueList: document.getElementById("queueList"),
    saveQueueAsPlaylistBtn: document.getElementById("saveQueueAsPlaylistBtn"),
    clearQueueBtn: document.getElementById("clearQueueBtn"),

    lyricsModal: document.getElementById("lyricsModal"),
    lyricsModalTitle: document.getElementById("lyricsModalTitle"),
    lyricsModalSub: document.getElementById("lyricsModalSub"),
    closeLyricsModalBtn: document.getElementById("closeLyricsModalBtn"),
    lyricsSearchQuery: document.getElementById("lyricsSearchQuery"),
    lyricsSearchBtn: document.getElementById("lyricsSearchBtn"),
    lyricsAutoResults: document.getElementById("lyricsAutoResults"),
    lyricsEditorInput: document.getElementById("lyricsEditorInput"),
    lyricsModalMsg: document.getElementById("lyricsModalMsg"),
    lyricsLoadLrcInput: document.getElementById("lyricsLoadLrcInput"),
    saveLyricsBtn: document.getElementById("saveLyricsBtn"),

    trackInfoModal: document.getElementById("trackInfoModal"),
    trackInfoTitle: document.getElementById("trackInfoTitle"),
    trackInfoSub: document.getElementById("trackInfoSub"),
    closeTrackInfoBtn: document.getElementById("closeTrackInfoBtn"),
    trackInfoGrid: document.getElementById("trackInfoGrid"),

    addToPlaylistModal: document.getElementById("addToPlaylistModal"),
    addToPlTitle: document.getElementById("addToPlTitle"),
    addToPlTrackName: document.getElementById("addToPlTrackName"),
    closeAddToPlModalBtn: document.getElementById("closeAddToPlModalBtn"),
    addToPlList: document.getElementById("addToPlList"),
    quickAddPlaylistForm: document.getElementById("quickAddPlaylistForm"),
    quickAddPlName: document.getElementById("quickAddPlName"),
  };

  function savePrefs() {
    try { localStorage.setItem(PREFS_KEY, JSON.stringify(pState.prefs)); } catch {}
  }

  function saveFavorites() {
    try { localStorage.setItem(FAVORITES_KEY, JSON.stringify(Array.from(pState.favorites))); } catch {}
  }

  function savePlayStats() {
    try { localStorage.setItem(PLAY_STATS_KEY, JSON.stringify(pState.playStats)); } catch {}
  }

  function recordPlayStart(track) {
    if (!track || !track.path) return;
    const prev = pState.playStats[track.path] || { count: 0, lastPlayed: 0 };
    pState.playStats[track.path] = {
      count: Number(prev.count || 0) + 1,
      lastPlayed: Date.now() / 1000,
    };
    savePlayStats();
    renderSmartPlaylists();
  }

  function formatTime(sec) {
    if (!Number.isFinite(sec) || sec < 0) return "0:00";
    const total = Math.floor(sec);
    const hrs = Math.floor(total / 3600);
    const mins = Math.floor((total % 3600) / 60);
    const secs = total % 60;
    if (hrs > 0) return `${hrs}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
    return `${mins}:${String(secs).padStart(2, "0")}`;
  }

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    let val = bytes;
    let idx = 0;
    while (val >= 1024 && idx < units.length - 1) {
      val /= 1024;
      idx++;
    }
    return `${val >= 100 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
  }

  function splitMultiValues(raw) {
    return String(raw || "")
      .split(/\s*(?:,|;|&|\bfeat\.?\b|\bft\.?\b|\bcon\b)\s*/i)
      .map((s) => s.trim())
      .filter(Boolean);
  }

  function activeMediaElement() {
    return (pState.currentTrack && pState.currentTrack.kind === "video") ? els.nativeVideoEl : els.nativeAudioEl;
  }

  function streamUrlFor(item) {
    return `/api/library/stream?path=${encodeURIComponent(item.path)}`;
  }

  function coverUrlFor(item, forceBust = false) {
    if (!item || (!item.has_cover && item.kind !== "video")) return null;
    const base = `/api/library/cover?path=${encodeURIComponent(item.path)}`;
    const bustTs = pState.coverBustMap.get(item.path);
    if (forceBust) return `${base}&t=${Date.now()}`;
    if (bustTs) return `${base}&t=${bustTs}`;
    return `${base}&m=${encodeURIComponent(String(item.mtime || 0))}`;
  }

  // =========================================================================
  // Web Audio API: 10-Band EQ + Preamp + Limiter + Balance L/R + Fade Gain
  // =========================================================================
  function ensureAudioGraph() {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return false;
    if (!pState.audioCtx) {
      try {
        const ctx = new AudioCtx();
        const preamp = ctx.createGain();
        const nodes = EQ_FREQS.map((freq, idx) => {
          const filter = ctx.createBiquadFilter();
          filter.frequency.value = freq;
          if (idx === 0) filter.type = "lowshelf";
          else if (idx === EQ_FREQS.length - 1) filter.type = "highshelf";
          else {
            filter.type = "peaking";
            filter.Q.value = 1.4;
          }
          return filter;
        });

        const limiter = ctx.createDynamicsCompressor();
        limiter.threshold.value = -1.0;
        limiter.knee.value = 4.0;
        limiter.ratio.value = 12.0;
        limiter.attack.value = 0.003;
        limiter.release.value = 0.15;

        const panner = typeof ctx.createStereoPanner === "function" ? ctx.createStereoPanner() : null;
        const fadeGain = ctx.createGain();
        fadeGain.gain.value = 1.0;

        const analyser = ctx.createAnalyser();
        analyser.fftSize = 128;
        analyser.smoothingTimeConstant = 0.8;

        preamp.connect(nodes[0]);
        for (let i = 0; i < nodes.length - 1; i++) nodes[i].connect(nodes[i + 1]);
        nodes[nodes.length - 1].connect(limiter);
        if (panner) {
          limiter.connect(panner);
          panner.connect(fadeGain);
        } else {
          limiter.connect(fadeGain);
        }
        fadeGain.connect(analyser);
        analyser.connect(ctx.destination);

        pState.audioCtx = ctx;
        pState.preampNode = preamp;
        pState.eqNodes = nodes;
        pState.limiterNode = limiter;
        pState.balanceNode = panner;
        pState.fadeGainNode = fadeGain;
        pState.analyserNode = analyser;

        try {
          pState.audioSource = ctx.createMediaElementSource(els.nativeAudioEl);
          pState.audioSource.connect(preamp);
        } catch {}
        try {
          pState.videoSource = ctx.createMediaElementSource(els.nativeVideoEl);
          pState.videoSource.connect(preamp);
        } catch {}
      } catch {
        return false;
      }
    }
    if (pState.audioCtx && pState.audioCtx.state === "suspended") {
      pState.audioCtx.resume().catch(() => {});
    }
    syncEqAudioNodes();
    return true;
  }

  function dbToGain(db) {
    return Math.pow(10, Number(db || 0) / 20);
  }

  function syncEqAudioNodes() {
    if (els.playerEqBadge) els.playerEqBadge.hidden = !pState.prefs.eqEnabled;
    if (!pState.audioCtx || !pState.preampNode) return;
    const enabled = Boolean(pState.prefs.eqEnabled);
    pState.preampNode.gain.value = enabled ? dbToGain(pState.prefs.eqPreamp) : 1.0;
    pState.eqNodes.forEach((node, idx) => {
      node.gain.value = enabled ? Number(pState.prefs.eqGains[idx] || 0) : 0;
    });
    if (pState.limiterNode) {
      pState.limiterNode.threshold.value = enabled && pState.prefs.eqLimiter ? -1.0 : 0.0;
      pState.limiterNode.ratio.value = enabled && pState.prefs.eqLimiter ? 20.0 : 1.0;
    }
    if (pState.balanceNode) {
      pState.balanceNode.pan.value = Math.max(-1, Math.min(1, Number(pState.prefs.eqBalance || 0)));
    }
  }

  function applyFadeRamp(toGain, durationMs) {
    if (!pState.audioCtx || !pState.fadeGainNode) return;
    const g = pState.fadeGainNode.gain;
    const now = pState.audioCtx.currentTime;
    const durSec = Math.max(0.02, Number(durationMs || 0) / 1000);
    g.cancelScheduledValues(now);
    g.setValueAtTime(g.value, now);
    g.linearRampToValueAtTime(toGain, now + durSec);
  }

  // =========================================================================
  // Dynamic Cover Color Extraction
  // =========================================================================
  function extractAndApplyDynamicColor(imgEl) {
    if (!pState.prefs.dynamicColor) {
      document.documentElement.style.setProperty("--player-accent", pState.prefs.accentColor || "#ff2d55");
      return;
    }
    try {
      const c = document.createElement("canvas");
      c.width = 24;
      c.height = 24;
      const ctx = c.getContext("2d");
      if (!ctx) return;
      ctx.drawImage(imgEl, 0, 0, 24, 24);
      const data = ctx.getImageData(0, 0, 24, 24).data;
      let bestR = 255, bestG = 45, bestB = 85, bestScore = -1;
      for (let i = 0; i < data.length; i += 4) {
        const r = data[i], g = data[i + 1], b = data[i + 2];
        const max = Math.max(r, g, b), min = Math.min(r, g, b);
        const lum = (max + min) / 510;
        const sat = max === min ? 0 : (max - min) / (255 - Math.abs(max + min - 255));
        const score = sat * 2.2 + (1 - Math.abs(lum - 0.55));
        if (max > 45 && min < 235 && score > bestScore) {
          bestScore = score;
          bestR = r; bestG = g; bestB = b;
        }
      }
      document.documentElement.style.setProperty("--player-accent", `rgb(${bestR}, ${bestG}, ${bestB})`);
    } catch {
      document.documentElement.style.setProperty("--player-accent", pState.prefs.accentColor || "#ff2d55");
    }
  }

  // =========================================================================
  // Canvas Visualizer
  // =========================================================================
  function startVisualizerLoop() {
    if (pState.visRaf) return;
    const draw = () => {
      const el = activeMediaElement();
      if (!el || el.paused || pState.prefs.visualizerStyle === "none" || !pState.analyserNode || pState.currentTrack?.kind === "video") {
        pState.visRaf = null;
        return;
      }
      renderVisualizerFrame();
      pState.visRaf = requestAnimationFrame(draw);
    };
    pState.visRaf = requestAnimationFrame(draw);
  }

  function renderVisualizerFrame() {
    const canvas = els.playerVisualizer;
    if (!canvas) return;
    const style = pState.prefs.visualizerStyle;
    const ctx2d = canvas.getContext("2d");
    if (!ctx2d) return;
    ctx2d.clearRect(0, 0, canvas.width, canvas.height);
    if (style === "none" || !pState.analyserNode) return;

    const accent = getComputedStyle(document.documentElement).getPropertyValue("--player-accent").trim() || "#ff2d55";
    ctx2d.fillStyle = accent;
    ctx2d.strokeStyle = accent;

    const bins = pState.analyserNode.frequencyBinCount;
    const data = new Uint8Array(bins);

    if (style === "wave") {
      pState.analyserNode.getByteTimeDomainData(data);
      ctx2d.lineWidth = 2.4;
      ctx2d.beginPath();
      const slice = canvas.width / bins;
      for (let i = 0; i < bins; i++) {
        const y = (data[i] / 255) * canvas.height;
        const x = i * slice;
        if (i === 0) ctx2d.moveTo(x, y);
        else ctx2d.lineTo(x, y);
      }
      ctx2d.stroke();
      return;
    }

    pState.analyserNode.getByteFrequencyData(data);
    if (style === "pulse") {
      const bass = (data[0] + data[1] + data[2] + data[3]) / (4 * 255);
      const mid = (data[8] + data[12] + data[16]) / (3 * 255);
      const cx = canvas.width / 2;
      const cy = canvas.height / 2;
      ctx2d.globalAlpha = 0.25 + bass * 0.55;
      ctx2d.beginPath();
      ctx2d.roundRect(cx - (60 + bass * 150), cy - 8, (60 + bass * 150) * 2, 16, 8);
      ctx2d.fill();
      ctx2d.globalAlpha = 0.7 + mid * 0.3;
      ctx2d.beginPath();
      ctx2d.roundRect(cx - (25 + mid * 95), cy - 4, (25 + mid * 95) * 2, 8, 4);
      ctx2d.fill();
      ctx2d.globalAlpha = 1;
      return;
    }

    const barCount = 32;
    const gap = 4;
    const barW = (canvas.width - gap * (barCount - 1)) / barCount;
    for (let i = 0; i < barCount; i++) {
      const val = data[i] / 255;
      const h = Math.max(4, val * (canvas.height - 6));
      const x = i * (barW + gap);
      const y = canvas.height - h;
      ctx2d.globalAlpha = 0.4 + val * 0.6;
      ctx2d.beginPath();
      ctx2d.roundRect(x, y, barW, h, 3);
      ctx2d.fill();
    }
    ctx2d.globalAlpha = 1;
  }

  // =========================================================================
  // Synced .lrc Lyrics Engine
  // =========================================================================
  function parseLrcText(raw) {
    const text = String(raw || "").replace(/\r\n/g, "\n").trim();
    if (!text) return { synced: false, lines: [] };
    const lines = [];
    let hasTimed = false;
    const tsRe = /\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\]/g;

    text.split("\n").forEach((rawLine) => {
      const matches = [...rawLine.matchAll(tsRe)];
      const cleanLine = rawLine.replace(tsRe, "").trim();
      if (matches.length > 0) {
        hasTimed = true;
        matches.forEach((m) => {
          const mins = parseInt(m[1], 10) || 0;
          const secs = parseInt(m[2], 10) || 0;
          const fracStr = m[3] || "0";
          const frac = parseInt(fracStr, 10) / Math.pow(10, fracStr.length);
          lines.push({ time: mins * 60 + secs + frac, text: cleanLine || "♪" });
        });
      } else if (cleanLine && !/^\[[a-z]+:/i.test(cleanLine)) {
        lines.push({ time: null, text: cleanLine });
      }
    });

    if (hasTimed) {
      lines.sort((a, b) => (a.time ?? 999999) - (b.time ?? 999999));
    }
    return { synced: hasTimed, lines };
  }

  async function loadLyricsForTrack(item) {
    pState.lyricsRaw = "";
    pState.lyricsLines = [];
    pState.lyricsSynced = false;
    pState.activeLyricIdx = -1;
    if (!item || !item.path) {
      renderLyricsPane();
      return;
    }
    els.lyricsStatus.textContent = "Cargando letra...";
    try {
      const resp = await fetch(`/api/library/lyrics?path=${encodeURIComponent(item.path)}`);
      const data = await resp.json().catch(() => ({}));
      if (!pState.currentTrack || pState.currentTrack.path !== item.path) return;
      if (resp.ok && data.found && data.lyrics) {
        pState.lyricsRaw = data.lyrics;
        const parsed = parseLrcText(data.lyrics);
        pState.lyricsLines = parsed.lines;
        pState.lyricsSynced = parsed.synced;
        els.lyricsStatus.textContent = parsed.synced ? "Letra sincronizada" : "Letra guardada";
      } else {
        els.lyricsStatus.textContent = "Sin letra guardada — pulsa Buscar letra";
      }
    } catch {
      if (!pState.currentTrack || pState.currentTrack.path !== item.path) return;
      els.lyricsStatus.textContent = "No se pudo consultar letra local";
    }
    renderLyricsPane();
  }

  function renderLyricsPane() {
    const show = Boolean(pState.lyricsOpen || pState.prefs.nowPlayingTheme === "lyrics");
    els.playerLyricsPane.hidden = !show;
    if (els.playerStageCard) {
      els.playerStageCard.classList.toggle("is-lyrics-open", show && pState.currentTrack?.kind !== "video");
    }
    els.playerLyricsBtn.className = show ? "apple-blue-pill" : "apple-secondary-pill";
    els.lyricsLinesBox.innerHTML = "";

    if (!pState.lyricsLines.length) {
      if (pState.lyricsRaw) {
        const pre = document.createElement("pre");
        pre.className = "lyrics-plain-text";
        pre.textContent = pState.lyricsRaw;
        els.lyricsLinesBox.appendChild(pre);
      }
      return;
    }

    pState.lyricsLines.forEach((line, idx) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "lyrics-line-btn";
      if (idx === pState.activeLyricIdx) btn.classList.add("is-active");
      btn.textContent = line.text;
      if (line.time !== null) {
        btn.addEventListener("click", () => {
          if (!pState.currentTrack) return;
          activeMediaElement().currentTime = line.time;
          updateActiveLyricLine(line.time, true);
        });
      }
      els.lyricsLinesBox.appendChild(btn);
    });
  }

  function updateActiveLyricLine(currentSec, forceScroll = false) {
    if (!pState.lyricsSynced || !pState.lyricsLines.length) return;
    let nextIdx = -1;
    for (let i = 0; i < pState.lyricsLines.length; i++) {
      const t = pState.lyricsLines[i].time;
      if (t !== null && t <= currentSec + 0.15) nextIdx = i;
    }
    if (nextIdx !== pState.activeLyricIdx || forceScroll) {
      pState.activeLyricIdx = nextIdx;
      const children = els.lyricsLinesBox.children;
      for (let i = 0; i < children.length; i++) {
        children[i].classList.toggle("is-active", i === nextIdx);
      }
      if (nextIdx >= 0 && children[nextIdx] && !els.playerLyricsPane.hidden) {
        children[nextIdx].scrollIntoView({ behavior: "smooth", block: "center" });
      }
    }
  }

  function openLyricsModal(autoRun = false) {
    if (!pState.currentTrack) return;
    els.lyricsModalSub.textContent = `${pState.currentTrack.title || pState.currentTrack.filename}`;
    els.lyricsSearchQuery.value = [pState.currentTrack.title || pState.currentTrack.filename, pState.currentTrack.artist].filter(Boolean).join(" ").trim();
    els.lyricsEditorInput.value = pState.lyricsRaw || "";
    els.lyricsAutoResults.innerHTML = "";
    els.lyricsAutoResults.hidden = true;
    els.lyricsModalMsg.hidden = true;
    els.lyricsModal.hidden = false;
    if (autoRun) searchLyricsOnline();
  }

  async function searchLyricsOnline() {
    const track = pState.currentTrack;
    const q = els.lyricsSearchQuery.value.trim();
    if (!q && !track) return;
    els.lyricsSearchBtn.disabled = true;
    els.lyricsSearchBtn.textContent = "Buscando...";
    els.lyricsModalMsg.hidden = true;
    try {
      const resp = await fetch("/api/library/lyrics/auto", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          query: q,
          title: track?.title || "",
          artist: track?.artist || "",
          album: track?.album || "",
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo buscar en LRCLIB.");
      const results = Array.isArray(data.results) ? data.results : [];
      els.lyricsAutoResults.innerHTML = "";
      if (!results.length) {
        els.lyricsAutoResults.hidden = true;
        els.lyricsModalMsg.textContent = "Sin letras encontradas. Prueba simplificar el título.";
        els.lyricsModalMsg.className = "meta-status-msg is-error";
        els.lyricsModalMsg.hidden = false;
        return;
      }
      results.forEach((cand) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "meta-cand-row";
        const tag = cand.has_synced ? "Sincronizada (.lrc)" : "Texto";
        btn.innerHTML = `<div class="meta-cand-copy"><strong>${escapeHtml(cand.title || q)} · ${tag}</strong><span>${escapeHtml([cand.artist, cand.album].filter(Boolean).join(" · "))}</span></div>`;
        btn.addEventListener("click", () => {
          els.lyricsEditorInput.value = cand.synced_lyrics || cand.plain_lyrics || "";
          els.lyricsModalMsg.textContent = "Letra cargada en el editor. Pulsa Guardar letra.";
          els.lyricsModalMsg.className = "meta-status-msg is-ok";
          els.lyricsModalMsg.hidden = false;
        });
        els.lyricsAutoResults.appendChild(btn);
      });
      els.lyricsAutoResults.hidden = false;
    } catch (err) {
      els.lyricsModalMsg.textContent = err instanceof Error ? err.message : "Error de red.";
      els.lyricsModalMsg.className = "meta-status-msg is-error";
      els.lyricsModalMsg.hidden = false;
    } finally {
      els.lyricsSearchBtn.disabled = false;
      els.lyricsSearchBtn.textContent = "Buscar auto";
    }
  }

  async function saveEditedLyrics() {
    if (!pState.currentTrack) return;
    els.saveLyricsBtn.disabled = true;
    try {
      const resp = await fetch("/api/library/lyrics", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          path: pState.currentTrack.path,
          lyrics: els.lyricsEditorInput.value,
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo guardar la letra.");
      pState.lyricsRaw = data.lyrics || "";
      const parsed = parseLrcText(pState.lyricsRaw);
      pState.lyricsLines = parsed.lines;
      pState.lyricsSynced = parsed.synced;
      pState.activeLyricIdx = -1;
      els.lyricsStatus.textContent = data.found ? (parsed.synced ? "Letra sincronizada" : "Letra guardada") : "Sin letra guardada";
      renderLyricsPane();
      els.lyricsModal.hidden = true;
    } catch (err) {
      els.lyricsModalMsg.textContent = err instanceof Error ? err.message : "Error al guardar.";
      els.lyricsModalMsg.className = "meta-status-msg is-error";
      els.lyricsModalMsg.hidden = false;
    } finally {
      els.saveLyricsBtn.disabled = false;
    }
  }

  // =========================================================================
  // Playback Engine + Native Lock-Screen Sync (Android / iOS / Web)
  // =========================================================================
  function syncNativeLockScreen(isPlaying) {
    const item = pState.currentTrack;
    if (!item) return;
    const el = activeMediaElement();
    const title = item.title || item.filename || "!Download";
    const artist = item.artist || "Juan Corporation";
    const album = item.album || item.folder_group || "";

    if (window.AndroidBridge && typeof window.AndroidBridge.updatePlaybackNotification === "function") {
      try {
        window.AndroidBridge.updatePlaybackNotification(title, artist, album, Boolean(isPlaying), item.path);
      } catch {}
    }
    if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.iosBridge) {
      try {
        window.webkit.messageHandlers.iosBridge.postMessage({
          action: "updateNowPlaying",
          title,
          artist,
          album,
          duration: Number.isFinite(el?.duration) ? el.duration : (item.duration || 0),
          elapsed: el?.currentTime || 0,
          isPlaying: Boolean(isPlaying),
        });
      } catch {}
    }
    if ("mediaSession" in navigator) {
      try {
        navigator.mediaSession.playbackState = isPlaying ? "playing" : "paused";
      } catch {}
    }
  }

  function pauseOtherElement(activeKind) {
    if (pState.pauseTimer) {
      clearTimeout(pState.pauseTimer);
      pState.pauseTimer = null;
    }
    if (activeKind === "video") els.nativeAudioEl.pause();
    else els.nativeVideoEl.pause();
  }

  function applyVideoFit() {
    const mode = pState.prefs.videoFit || "contain";
    const entry = VIDEO_FIT_MODES.find((m) => m.key === mode) || VIDEO_FIT_MODES[0];
    if (els.nativeVideoEl) {
      els.nativeVideoEl.style.objectFit = entry.fit;
      els.nativeVideoEl.style.transform = entry.scale !== 1 ? `scale(${entry.scale})` : "";
    }
    if (els.videoFitBtn) {
      els.videoFitBtn.textContent = entry.label;
      els.videoFitBtn.title = `Ajuste de video: ${entry.label}`;
    }
  }

  function applyVideoBrightness(val) {
    pState.videoBrightness = Math.max(0.25, Math.min(1.0, Number(val) || 1));
    if (els.nativeVideoEl) {
      els.nativeVideoEl.style.filter = pState.videoBrightness < 0.99 ? `brightness(${pState.videoBrightness.toFixed(2)})` : "";
    }
    const pct = Math.round(pState.videoBrightness * 100);
    if (els.videoBrightBar) els.videoBrightBar.style.height = `${pct}%`;
    if (els.videoBrightVal) els.videoBrightVal.textContent = `${pct}%`;
    if (els.videoHudBrightTag) els.videoHudBrightTag.textContent = `☀️ ${pct}%`;
  }

  function showVideoBrightHud() {
    if (!els.videoBrightHud) return;
    els.videoBrightHud.hidden = false;
    clearTimeout(pState.videoBrightHudTimer);
    pState.videoBrightHudTimer = setTimeout(() => {
      if (els.videoBrightHud) els.videoBrightHud.hidden = true;
    }, 1100);
  }

  function syncVideoVolMeters() {
    const vol = pState.muted ? 0 : Number(els.nativeVideoEl?.volume ?? pState.prefs.volume ?? 1);
    const pct = Math.round(vol * 100);
    if (els.videoVolBar) els.videoVolBar.style.height = `${pct}%`;
    if (els.videoVolVal) els.videoVolVal.textContent = `${pct}%`;
    if (els.videoHudVolTag) els.videoHudVolTag.textContent = `${pct === 0 ? "🔇" : "🔊"} ${pct}%`;
  }

  function showVideoVolHud() {
    syncVideoVolMeters();
    if (!els.videoVolHud) return;
    els.videoVolHud.hidden = false;
    clearTimeout(pState.videoVolHudTimer);
    pState.videoVolHudTimer = setTimeout(() => {
      if (els.videoVolHud) els.videoVolHud.hidden = true;
    }, 1100);
  }

  function showVideoHud(autoHide = true) {
    if (!els.videoStage) return;
    els.videoStage.classList.remove("is-hud-hidden");
    clearTimeout(pState.videoHudTimer);
    if (autoHide && !els.nativeVideoEl.paused && els.videoUpNextDrawer.hidden && els.videoSubPopover.hidden) {
      pState.videoHudTimer = setTimeout(() => {
        if (els.videoStage && !els.nativeVideoEl.paused && els.videoUpNextDrawer.hidden && els.videoSubPopover.hidden) {
          els.videoStage.classList.add("is-hud-hidden");
        }
      }, 3200);
    }
  }

  function setVideoLocked(locked) {
    pState.videoLocked = Boolean(locked);
    if (els.videoStage) els.videoStage.classList.toggle("is-locked", pState.videoLocked);
    if (els.videoUnlockBtn) els.videoUnlockBtn.hidden = !pState.videoLocked;
    if (els.videoLockBtn) {
      els.videoLockBtn.textContent = pState.videoLocked ? "🔒" : "🔓";
      els.videoLockBtn.classList.toggle("is-active", pState.videoLocked);
    }
    if (pState.videoLocked) {
      if (els.videoUpNextDrawer) els.videoUpNextDrawer.hidden = true;
      if (els.videoSubPopover) els.videoSubPopover.hidden = true;
    } else {
      showVideoHud(true);
    }
  }

  function cycleVideoFit() {
    const cur = pState.prefs.videoFit || "contain";
    const idx = VIDEO_FIT_MODES.findIndex((m) => m.key === cur);
    const next = VIDEO_FIT_MODES[(idx + 1) % VIDEO_FIT_MODES.length];
    pState.prefs.videoFit = next.key;
    savePrefs();
    applyVideoFit();
    if (els.videoSeekHud) {
      els.videoSeekHud.textContent = `Ajuste: ${next.label}`;
      els.videoSeekHud.hidden = false;
      setTimeout(() => { if (els.videoSeekHud) els.videoSeekHud.hidden = true; }, 1000);
    }
  }

  function openNowPlayingSheet() {
    if (!els.nowPlayingSheet) return;
    pState.nowPlayingOpen = true;
    els.nowPlayingSheet.hidden = false;
    if (els.playerStageCard) {
      els.playerStageCard.style.transform = "";
    }
    document.body.classList.add("np-open");
    syncMiniPlayerVisibility();
    applyVideoFit();
    if (pState.activeLyricIdx >= 0 && !els.playerLyricsPane.hidden) {
      const target = els.lyricsLinesBox.children[pState.activeLyricIdx];
      if (target) target.scrollIntoView({ behavior: "smooth", block: "center" });
    }
  }

  function closeNowPlayingSheet() {
    if (!els.nowPlayingSheet) return;
    pState.nowPlayingOpen = false;
    els.nowPlayingSheet.hidden = true;
    if (els.playerStageCard) {
      els.playerStageCard.style.transform = "";
    }
    document.body.classList.remove("np-open");
    syncMiniPlayerVisibility();
  }

  function playTrackItem(item, queueList = null, bustCover = false, options = {}) {
    if (!item || !item.path) return;
    if (Array.isArray(queueList) && queueList.length > 0) {
      pState.queue = queueList.slice();
    } else if (!pState.queue.some((q) => q.path === item.path)) {
      pState.queue = pState.library.slice();
    }
    pState.queueIndex = pState.queue.findIndex((q) => q.path === item.path);
    pState.currentTrack = item;
    pState.loopA = null;
    pState.loopB = null;
    if (options.context) pState.nowPlayingContext = options.context;
    else if (item.album) pState.nowPlayingContext = item.album;
    else if (item.kind === "video") pState.nowPlayingContext = "Videos";
    else pState.nowPlayingContext = "Reproduciendo ahora";
    if (els.npContextLabel) els.npContextLabel.textContent = pState.nowPlayingContext;
    updateAbLoopBadge();

    ensureAudioGraph();
    pauseOtherElement(item.kind);

    const isVideo = item.kind === "video";
    els.videoStage.hidden = !isVideo;
    els.audioStage.hidden = isVideo;
    els.playerTagCurrentBtn.hidden = isVideo;
    applyVideoFit();

    const mediaEl = activeMediaElement();
    mediaEl.src = streamUrlFor(item);
    mediaEl.volume = pState.muted ? 0 : Number(pState.prefs.volume || 1);
    mediaEl.playbackRate = Number(pState.prefs.speed || 1);

    if (pState.fadeGainNode && pState.audioCtx) {
      const now = pState.audioCtx.currentTime;
      pState.fadeGainNode.gain.cancelScheduledValues(now);
      if (pState.prefs.fadeEnabled) {
        pState.fadeGainNode.gain.setValueAtTime(0.01, now);
        applyFadeRamp(1.0, pState.prefs.fadeDurationMs);
      } else {
        pState.fadeGainNode.gain.setValueAtTime(1.0, now);
      }
    }

    updateNowPlayingUI(item, bustCover);
    loadLyricsForTrack(item);
    if (isVideo) {
      if (els.videoHudTitle) els.videoHudTitle.textContent = item.title || item.filename;
      if (els.videoHudSpeedBtn) els.videoHudSpeedBtn.textContent = `${pState.prefs.speed || 1}x`;
      applyVideoBrightness(pState.videoBrightness);
      syncVideoVolMeters();
      loadVideoSubtitles(item);
      renderVideoUpNextDrawer();
      showVideoHud(true);
    } else {
      if (pState.videoSubMode === "live") stopLiveSubtitles();
      if (els.videoUpNextDrawer) els.videoUpNextDrawer.hidden = true;
      if (els.videoSubPopover) els.videoSubPopover.hidden = true;
    }
    if (isVideo || options.openSheet) {
      openNowPlayingSheet();
    }

    mediaEl.play().then(() => {
      updatePlayButtons(true);
      startVisualizerLoop();
      updateMediaSession(item);
      syncNativeLockScreen(true);
      recordPlayStart(item);
    }).catch(() => {
      updatePlayButtons(false);
    });
  }

  function updateNowPlayingUI(item, forceBust = false) {
    if (!item) return;
    els.playerNowTitle.textContent = item.title || item.filename;
    const subParts = [item.artist, item.album].filter(Boolean);
    els.playerNowSub.textContent = subParts.length ? subParts.join(" · ") : (item.folder_group || "Archivo local");
    const fmtParts = [item.ext];
    if (item.bitrate) fmtParts.push(`${item.bitrate} kbps`);
    els.playerFormatPill.textContent = fmtParts.join(" · ");

    const coverUrl = coverUrlFor(item, forceBust);
    if (coverUrl) {
      els.playerArtwork.onload = () => {
        els.playerArtwork.hidden = false;
        els.playerArtFallback.hidden = true;
        extractAndApplyDynamicColor(els.playerArtwork);
      };
      els.playerArtwork.onerror = () => {
        els.playerArtwork.hidden = true;
        els.playerArtFallback.hidden = false;
        els.playerAmbientBg.hidden = true;
        document.documentElement.style.setProperty("--player-accent", pState.prefs.accentColor || "#ff2d55");
      };
      els.playerArtwork.src = coverUrl;
      els.playerArtwork.hidden = false;
      els.playerArtFallback.hidden = true;

      els.playerAmbientBg.src = coverUrl;
      els.playerAmbientBg.hidden = !pState.prefs.ambientBg;
      if (els.miniPlayerThumb) {
        els.miniPlayerThumb.onerror = () => {
          els.miniPlayerThumb.hidden = true;
          els.miniPlayerFallback.textContent = item.kind === "video" ? "🎬" : "♪";
          els.miniPlayerFallback.hidden = false;
        };
        els.miniPlayerThumb.src = coverUrl;
        els.miniPlayerThumb.hidden = false;
        els.miniPlayerFallback.hidden = true;
      }
    } else {
      els.playerArtwork.removeAttribute("src");
      els.playerArtwork.hidden = true;
      els.playerArtFallback.hidden = false;
      els.playerAmbientBg.hidden = true;
      document.documentElement.style.setProperty("--player-accent", pState.prefs.accentColor || "#ff2d55");
      if (els.miniPlayerThumb) {
        els.miniPlayerThumb.hidden = true;
        els.miniPlayerFallback.textContent = item.kind === "video" ? "🎬" : "♪";
        els.miniPlayerFallback.hidden = false;
      }
    }

    els.miniPlayerTitle.textContent = item.title || item.filename;
    els.miniPlayerSub.textContent = subParts.length ? subParts.join(" · ") : `!Download · ${item.ext}`;
    updateFavoriteButton();
    syncMiniPlayerVisibility();
    renderActiveLibraryView();
  }

  function updateFavoriteButton() {
    if (!els.playerFavBtn) return;
    const isFav = Boolean(pState.currentTrack && pState.favorites.has(pState.currentTrack.path));
    els.playerFavBtn.classList.toggle("is-fav", isFav);
    els.playerFavBtn.textContent = isFav ? "♥" : "♡";
  }

  function toggleFavorite(path) {
    if (!path) return;
    if (pState.favorites.has(path)) pState.favorites.delete(path);
    else pState.favorites.add(path);
    saveFavorites();
    updateFavoriteButton();
    renderActiveLibraryView();
    renderSmartPlaylists();
  }

  function syncPlayingRowIndicators(playing) {
    const activePath = pState.currentTrack ? pState.currentTrack.path : "";
    document.querySelectorAll(".library-row[data-track-path]").forEach((row) => {
      const isCur = Boolean(activePath && row.dataset.trackPath === activePath);
      row.classList.toggle("is-selected", isCur);
      const artWrap = row.querySelector(".library-thumb-sq");
      if (!artWrap) return;
      const existingBars = artWrap.querySelector(".eq-playing-bars");
      if (isCur && playing) {
        if (!existingBars) {
          const bars = document.createElement("div");
          bars.className = "eq-playing-bars";
          bars.innerHTML = "<span></span><span></span><span></span>";
          artWrap.appendChild(bars);
        }
      } else if (existingBars) {
        existingBars.remove();
      }
    });
    document.querySelectorAll(".video-cinema-card[data-track-path]").forEach((card) => {
      card.classList.toggle("is-playing", Boolean(activePath && card.dataset.trackPath === activePath));
    });
  }

  function updatePlayButtons(forcePlaying = null) {
    const el = activeMediaElement();
    const playing = forcePlaying !== null
      ? Boolean(forcePlaying)
      : Boolean(pState.currentTrack && el && !el.paused && !el.ended);
    els.playerPlayBtn.classList.toggle("is-playing", playing);
    els.playerPlayBtn.setAttribute("aria-pressed", String(playing));
    if (els.nowPlayingSheet) {
      els.nowPlayingSheet.classList.toggle("is-playing", playing);
    }
    if (els.miniPlayerPlayBtn) {
      els.miniPlayerPlayBtn.textContent = playing ? "⏸" : "▶";
    }
    if (els.videoHudPlayBtn) {
      els.videoHudPlayBtn.textContent = playing ? "⏸" : "▶";
    }
    syncPlayingRowIndicators(playing);
  }

  function syncMiniPlayerVisibility() {
    if (!els.miniPlayer) return;
    const show = Boolean(pState.currentTrack && pState.prefs.miniPlayerEnabled && !pState.nowPlayingOpen);
    els.miniPlayer.hidden = !show;
    document.body.classList.toggle("has-mini-player", show);
  }

  function togglePlayPause(explicitAction = "toggle") {
    if (!pState.currentTrack) {
      const list = filteredLibraryItems();
      if (list.length > 0) playTrackItem(list[0], list);
      else if (pState.library.length > 0) playTrackItem(pState.library[0], pState.library);
      return;
    }
    ensureAudioGraph();
    if (pState.pauseTimer) {
      clearTimeout(pState.pauseTimer);
      pState.pauseTimer = null;
    }
    const el = activeMediaElement();
    const shouldPlay = explicitAction === "play" ? true : (explicitAction === "pause" ? false : (el.paused || el.ended));

    if (shouldPlay) {
      if (pState.fadeGainNode && pState.audioCtx) {
        const now = pState.audioCtx.currentTime;
        pState.fadeGainNode.gain.cancelScheduledValues(now);
        if (pState.prefs.fadeEnabled) {
          pState.fadeGainNode.gain.setValueAtTime(0.01, now);
          applyFadeRamp(1.0, pState.prefs.fadeDurationMs);
        } else {
          pState.fadeGainNode.gain.setValueAtTime(1.0, now);
        }
      }
      el.play().then(() => {
        updatePlayButtons(true);
        startVisualizerLoop();
        syncNativeLockScreen(true);
      }).catch(() => updatePlayButtons(false));
    } else {
      if (pState.prefs.fadeEnabled && pState.fadeGainNode && pState.audioCtx) {
        const ms = Number(pState.prefs.fadeDurationMs || 450);
        applyFadeRamp(0.01, ms);
        updatePlayButtons(false);
        syncNativeLockScreen(false);
        pState.pauseTimer = setTimeout(() => {
          el.pause();
          if (pState.fadeGainNode && pState.audioCtx) {
            const now = pState.audioCtx.currentTime;
            pState.fadeGainNode.gain.cancelScheduledValues(now);
            pState.fadeGainNode.gain.setValueAtTime(1.0, now);
          }
          pState.pauseTimer = null;
        }, Math.min(850, ms));
      } else {
        if (pState.fadeGainNode && pState.audioCtx) {
          const now = pState.audioCtx.currentTime;
          pState.fadeGainNode.gain.cancelScheduledValues(now);
          pState.fadeGainNode.gain.setValueAtTime(1.0, now);
        }
        el.pause();
        updatePlayButtons(false);
        syncNativeLockScreen(false);
      }
    }
  }

  function playNext(fromEnded = false) {
    if (fromEnded && pState.sleepMode === "eot") {
      pState.sleepMode = "off";
      updateSleepBadge();
      updatePlayButtons(false);
      syncNativeLockScreen(false);
      return;
    }
    if (pState.repeat === "one" && fromEnded && pState.currentTrack) {
      const el = activeMediaElement();
      el.currentTime = 0;
      el.play().then(() => updatePlayButtons(true)).catch(() => {});
      return;
    }
    const q = pState.queue.length ? pState.queue : pState.library;
    if (!q.length) return;
    if (fromEnded && !pState.prefs.autoAdvance && pState.repeat === "off") {
      updatePlayButtons(false);
      syncNativeLockScreen(false);
      return;
    }

    let nextIdx;
    if (pState.shuffle && q.length > 1) {
      do {
        nextIdx = Math.floor(Math.random() * q.length);
      } while (nextIdx === pState.queueIndex);
    } else {
      nextIdx = pState.queueIndex + 1;
      if (nextIdx >= q.length) {
        if (pState.repeat === "all" || !fromEnded) nextIdx = 0;
        else {
          updatePlayButtons(false);
          syncNativeLockScreen(false);
          return;
        }
      }
    }
    playTrackItem(q[nextIdx], q);
  }

  function playPrev() {
    const el = activeMediaElement();
    if (el && el.currentTime > 4) {
      el.currentTime = 0;
      return;
    }
    const q = pState.queue.length ? pState.queue : pState.library;
    if (!q.length) return;
    let prevIdx = pState.queueIndex - 1;
    if (prevIdx < 0) prevIdx = q.length - 1;
    playTrackItem(q[prevIdx], q);
  }

  function seekDelta(deltaSec) {
    if (!pState.currentTrack) return;
    const el = activeMediaElement();
    const dur = Number.isFinite(el.duration) ? el.duration : 0;
    el.currentTime = Math.max(0, Math.min(dur || 99999, (el.currentTime || 0) + deltaSec));
  }

  function addTrackAsPlayNext(item) {
    if (!item) return;
    if (!pState.queue.length) {
      playTrackItem(item, [item]);
      return;
    }
    const existingIdx = pState.queue.findIndex((q) => q.path === item.path);
    if (existingIdx >= 0 && existingIdx !== pState.queueIndex) {
      pState.queue.splice(existingIdx, 1);
      if (existingIdx < pState.queueIndex) pState.queueIndex -= 1;
    }
    pState.queue.splice(Math.max(0, pState.queueIndex + 1), 0, item);
    renderLyricsPane();
  }

  function updateMediaSession(item) {
    if (!("mediaSession" in navigator) || !item) return;
    try {
      const art = coverUrlFor(item);
      navigator.mediaSession.metadata = new MediaMetadata({
        title: item.title || item.filename,
        artist: item.artist || "!Download",
        album: item.album || "Juan Corporation",
        artwork: art ? [{ src: new URL(art, window.location.origin).href, sizes: "512x512", type: "image/jpeg" }] : [],
      });
      navigator.mediaSession.setActionHandler("play", () => togglePlayPause("play"));
      navigator.mediaSession.setActionHandler("pause", () => togglePlayPause("pause"));
      navigator.mediaSession.setActionHandler("previoustrack", playPrev);
      navigator.mediaSession.setActionHandler("nexttrack", () => playNext(false));
      navigator.mediaSession.setActionHandler("seekbackward", () => seekDelta(-10));
      navigator.mediaSession.setActionHandler("seekforward", () => seekDelta(10));
    } catch {}
  }

  function cycleSpeed() {
    const cur = Number(pState.prefs.speed || 1);
    const idx = SPEED_STEPS.findIndex((s) => Math.abs(s - cur) < 0.01);
    const next = SPEED_STEPS[(idx + 1) % SPEED_STEPS.length];
    pState.prefs.speed = next;
    savePrefs();
    els.nativeAudioEl.playbackRate = next;
    els.nativeVideoEl.playbackRate = next;
    els.playerSpeedBtn.textContent = `${next}x`;
    if (els.videoHudSpeedBtn) els.videoHudSpeedBtn.textContent = `${next}x`;
  }

  function cycleSleepTimer() {
    if (pState.sleepInterval) {
      clearInterval(pState.sleepInterval);
      pState.sleepInterval = null;
    }
    if (pState.sleepMode === "off") {
      pState.sleepMode = "timer";
      pState.sleepRemainingSec = 15 * 60;
    } else if (pState.sleepMode === "timer") {
      const mins = Math.ceil(pState.sleepRemainingSec / 60);
      const nextStep = SLEEP_STEPS.find((m) => m > mins);
      if (nextStep) pState.sleepRemainingSec = nextStep * 60;
      else {
        pState.sleepMode = "eot";
        pState.sleepRemainingSec = 0;
      }
    } else {
      pState.sleepMode = "off";
      pState.sleepRemainingSec = 0;
    }

    if (pState.sleepMode === "timer") {
      pState.sleepInterval = setInterval(() => {
        pState.sleepRemainingSec -= 1;
        if (pState.sleepRemainingSec <= 0) {
          clearInterval(pState.sleepInterval);
          pState.sleepInterval = null;
          pState.sleepMode = "off";
          els.nativeAudioEl.pause();
          els.nativeVideoEl.pause();
          updatePlayButtons(false);
          syncNativeLockScreen(false);
        }
        updateSleepBadge();
      }, 1000);
    }
    updateSleepBadge();
  }

  function updateSleepBadge() {
    if (pState.sleepMode === "timer") {
      const txt = `⏱ ${formatTime(pState.sleepRemainingSec)}`;
      els.sleepTimerBadge.textContent = txt;
      els.sleepTimerBadge.hidden = false;
      els.playerSleepBtn.textContent = txt;
    } else if (pState.sleepMode === "eot") {
      els.sleepTimerBadge.textContent = "⏱ Fin de pista";
      els.sleepTimerBadge.hidden = false;
      els.playerSleepBtn.textContent = "Fin de pista";
    } else {
      els.sleepTimerBadge.hidden = true;
      els.playerSleepBtn.textContent = "Temporizador";
    }
  }

  function handleAbButton() {
    if (!pState.currentTrack) return;
    const el = activeMediaElement();
    if (pState.loopA === null) {
      pState.loopA = el.currentTime || 0;
      pState.loopB = null;
    } else if (pState.loopB === null) {
      const now = el.currentTime || 0;
      if (now > pState.loopA + 0.4) pState.loopB = now;
      else pState.loopA = null;
    } else {
      pState.loopA = null;
      pState.loopB = null;
    }
    updateAbLoopBadge();
  }

  function updateAbLoopBadge() {
    if (pState.loopA !== null && pState.loopB !== null) {
      els.abLoopBadge.textContent = `A-B ${formatTime(pState.loopA)}–${formatTime(pState.loopB)}`;
      els.abLoopBadge.hidden = false;
      els.playerAbBtn.textContent = "Quitar A-B";
    } else if (pState.loopA !== null) {
      els.abLoopBadge.textContent = `A: ${formatTime(pState.loopA)} → ?`;
      els.abLoopBadge.hidden = false;
      els.playerAbBtn.textContent = "Marcar B";
    } else {
      els.abLoopBadge.hidden = true;
      els.playerAbBtn.textContent = "Bucle A-B";
    }
  }

  function bindMediaEvents(el) {
    el.addEventListener("timeupdate", () => {
      if (el !== activeMediaElement()) return;
      const dur = Number.isFinite(el.duration) ? el.duration : 0;
      const cur = el.currentTime || 0;

      if (pState.loopA !== null && pState.loopB !== null && cur >= pState.loopB) {
        el.currentTime = pState.loopA;
      }

      if (!pState.seeking && dur > 0) {
        els.playerSeek.max = String(dur);
        els.playerSeek.value = String(cur);
        if (els.videoHudSeek) {
          els.videoHudSeek.max = String(dur);
          els.videoHudSeek.value = String(cur);
        }
      }
      const curStr = formatTime(cur);
      const durStr = dur > 0 ? formatTime(dur) : formatTime(pState.currentTrack?.duration || 0);
      els.playerCurrentTime.textContent = curStr;
      els.playerDuration.textContent = durStr;
      if (els.videoHudCurTime) els.videoHudCurTime.textContent = curStr;
      if (els.videoHudDurTime) els.videoHudDurTime.textContent = durStr;
      if (els.miniPlayerProgress && dur > 0) {
        els.miniPlayerProgress.style.width = `${Math.min(100, (cur / dur) * 100)}%`;
      }
      if (!el.paused && !els.playerPlayBtn.classList.contains("is-playing")) {
        updatePlayButtons(true);
      }
      updateActiveLyricLine(cur);
      if (pState.currentTrack?.kind === "video") {
        updateActiveVideoSubtitle(cur);
      }
      if (Math.abs(cur - pState.lastNativeSyncSec) >= 5) {
        pState.lastNativeSyncSec = cur;
        syncNativeLockScreen(!el.paused);
      }
    });

    el.addEventListener("play", () => {
      if (el === activeMediaElement()) {
        updatePlayButtons(true);
        startVisualizerLoop();
        syncNativeLockScreen(true);
      }
    });
    el.addEventListener("playing", () => {
      if (el === activeMediaElement()) {
        updatePlayButtons(true);
        startVisualizerLoop();
      }
    });
    el.addEventListener("pause", () => {
      if (el === activeMediaElement() && !pState.pauseTimer) {
        updatePlayButtons(false);
        syncNativeLockScreen(false);
      }
    });
    el.addEventListener("ended", () => {
      if (el === activeMediaElement()) playNext(true);
    });
  }

  // =========================================================================
  // Library, Albums, Artists, Genres, File Explorer, Smart Playlists
  // =========================================================================
  async function refreshLibrary() {
    try {
      const scope = pState.prefs.libraryScope === "app" ? "app" : "all";
      const [libResp, plResp] = await Promise.all([
        fetch(`/api/library/files?scope=${encodeURIComponent(scope)}`),
        fetch("/api/library/playlists"),
      ]);
      if (libResp.ok) {
        const libData = await libResp.json();
        pState.library = Array.isArray(libData.items) ? libData.items : [];
        pState.mediaPermissionGranted = libData.media_permission_granted !== false;
        if (pState.currentTrack) {
          const fresh = pState.library.find((i) => i.path === pState.currentTrack.path);
          if (fresh) pState.currentTrack = fresh;
        }
      }
      if (plResp.ok) {
        const plData = await plResp.json();
        pState.playlists = Array.isArray(plData.playlists) ? plData.playlists : [];
      }
      updateLibraryToolbarControls();
      renderActiveLibraryView();
      renderPlaylistsTab();
    } catch {}
  }

  function updateLibraryToolbarControls() {
    const hasDesktopFolderBtn = Boolean(window.pywebview && window.pywebview.api && window.pywebview.api.select_download_folder);
    els.addScanFolderBtn.hidden = !hasDesktopFolderBtn;
    els.androidMediaPermBanner.hidden = pState.mediaPermissionGranted || pState.prefs.libraryScope === "app";
    els.libraryScopeBtn.textContent = pState.prefs.libraryScope === "app" ? "Solo !Download" : "Todo el dispositivo";
    els.libraryScopeBtn.className = pState.prefs.libraryScope === "app" ? "apple-secondary-pill" : "apple-blue-pill";
    els.librarySortSelect.value = pState.prefs.sortBy || "recent";
  }

  function sortItems(items) {
    const mode = pState.prefs.sortBy || "recent";
    const arr = items.slice();
    if (mode === "title") arr.sort((a, b) => (a.title || a.filename).localeCompare(b.title || b.filename));
    else if (mode === "artist") arr.sort((a, b) => (a.artist || "zzz").localeCompare(b.artist || "zzz") || (a.title || "").localeCompare(b.title || ""));
    else if (mode === "album") arr.sort((a, b) => (a.album || a.folder_group || "zzz").localeCompare(b.album || b.folder_group || "zzz"));
    else if (mode === "duration") arr.sort((a, b) => Number(b.duration || 0) - Number(a.duration || 0));
    else arr.sort((a, b) => Number(b.mtime || 0) - Number(a.mtime || 0));
    return arr;
  }

  function filteredLibraryItems(kindFilter = "all", onlyFavorites = false) {
    const q = pState.searchQuery.trim().toLowerCase();
    const filtered = pState.library.filter((item) => {
      if (onlyFavorites && !pState.favorites.has(item.path)) return false;
      if (kindFilter !== "all" && item.kind !== kindFilter) return false;
      if (!q) return true;
      const hay = `${item.title} ${item.artist} ${item.album} ${item.genre || ""} ${item.filename} ${item.folder_path || ""} ${item.folder_group || ""}`.toLowerCase();
      return hay.includes(q);
    });
    return sortItems(filtered);
  }

  function createThumbElement(item, className, fallbackEmoji) {
    const wrap = document.createElement("div");
    wrap.className = className;
    const covUrl = coverUrlFor(item);
    if (covUrl) {
      const img = document.createElement("img");
      img.src = covUrl;
      img.alt = "";
      img.loading = "lazy";
      img.onerror = () => {
        img.remove();
        const span = document.createElement("span");
        span.textContent = fallbackEmoji;
        wrap.prepend(span);
      };
      wrap.appendChild(img);
    } else {
      const span = document.createElement("span");
      span.textContent = fallbackEmoji;
      wrap.appendChild(span);
    }
    return wrap;
  }

  function renderTrackRow(item, queueList, indexNum = null, contextLabel = "Biblioteca") {
    const row = document.createElement("div");
    row.className = "inset-row library-row";
    row.dataset.trackPath = item.path || "";
    const isCurrent = Boolean(pState.currentTrack && pState.currentTrack.path === item.path);
    if (isCurrent) row.classList.add("is-selected");

    if (indexNum !== null) {
      const num = document.createElement("span");
      num.className = "track-num-col";
      num.textContent = String(indexNum);
      row.appendChild(num);
    }

    const artWrap = document.createElement("button");
    artWrap.type = "button";
    artWrap.className = `library-thumb-sq ${item.kind === "video" ? "sf-blue" : "sf-pink"}`;
    const covUrl = coverUrlFor(item);
    if (covUrl) {
      const img = document.createElement("img");
      img.src = covUrl;
      img.alt = "";
      img.loading = "lazy";
      img.onerror = () => {
        img.remove();
        artWrap.textContent = item.kind === "video" ? "🎬" : "♪";
      };
      artWrap.appendChild(img);
    } else {
      artWrap.textContent = item.kind === "video" ? "🎬" : "♪";
    }
    const activeEl = activeMediaElement();
    if (isCurrent && activeEl && !activeEl.paused && !activeEl.ended) {
      const bars = document.createElement("div");
      bars.className = "eq-playing-bars";
      bars.innerHTML = "<span></span><span></span><span></span>";
      artWrap.appendChild(bars);
    }
    artWrap.addEventListener("click", () => playTrackItem(item, queueList, false, { context: contextLabel }));

    const main = document.createElement("button");
    main.type = "button";
    main.className = "inset-row-main library-row-main-btn";
    const title = document.createElement("span");
    title.className = "inset-row-title";
    title.textContent = item.title || item.filename;
    const sub = document.createElement("span");
    sub.className = "inset-row-sub";
    const subParts = [];
    if (item.artist) subParts.push(item.artist);
    if (item.album) subParts.push(item.album);
    else if (item.folder_group) subParts.push(item.folder_group);
    subParts.push(item.ext);
    sub.textContent = subParts.join(" · ");
    main.append(title, sub);
    main.addEventListener("click", () => playTrackItem(item, queueList, false, { context: contextLabel }));

    const actions = document.createElement("div");
    actions.className = "library-row-actions";

    if (item.duration) {
      const dur = document.createElement("span");
      dur.className = "track-duration-col";
      dur.textContent = formatTime(item.duration);
      actions.appendChild(dur);
    }

    const favBtn = document.createElement("button");
    favBtn.type = "button";
    const isFav = pState.favorites.has(item.path);
    favBtn.className = `fav-heart-btn ${isFav ? "is-fav" : ""}`;
    favBtn.textContent = isFav ? "♥" : "♡";
    favBtn.title = "Favorito";
    favBtn.addEventListener("click", () => toggleFavorite(item.path));
    actions.appendChild(favBtn);

    const moreBtn = document.createElement("button");
    moreBtn.type = "button";
    moreBtn.className = "track-more-btn";
    moreBtn.textContent = "⋯";
    moreBtn.title = "Más opciones";
    moreBtn.setAttribute("aria-label", `Opciones para ${item.title || item.filename}`);
    moreBtn.addEventListener("click", () => openTrackActionSheet(item));
    actions.appendChild(moreBtn);

    row.append(artWrap, main, actions);
    return row;
  }

  function applyDetailHeroBanner(bgEl, imgEl, fallbackEl, item, fallbackEmoji) {
    const url = item ? coverUrlFor(item) : null;
    if (bgEl) {
      if (url) {
        bgEl.src = url;
        bgEl.hidden = false;
      } else {
        bgEl.removeAttribute("src");
        bgEl.hidden = true;
      }
    }
    if (imgEl && fallbackEl) {
      if (url) {
        imgEl.onerror = () => {
          imgEl.hidden = true;
          fallbackEl.textContent = fallbackEmoji;
          fallbackEl.hidden = false;
        };
        imgEl.src = url;
        imgEl.hidden = false;
        fallbackEl.hidden = true;
      } else {
        imgEl.removeAttribute("src");
        imgEl.hidden = true;
        fallbackEl.textContent = fallbackEmoji;
        fallbackEl.hidden = false;
      }
    }
  }

  function buildPlaylistArtElement(tracks, kind) {
    const box = document.createElement("div");
    const uniqueCovers = [];
    const seenUrls = new Set();
    for (const t of tracks) {
      const u = coverUrlFor(t);
      if (u && !seenUrls.has(u)) {
        seenUrls.add(u);
        uniqueCovers.push({ url: u, item: t });
        if (uniqueCovers.length >= 4) break;
      }
    }
    if (uniqueCovers.length >= 2) {
      box.className = "pl-collage is-2x2";
      for (let i = 0; i < 4; i++) {
        const entry = uniqueCovers[i % uniqueCovers.length];
        const img = document.createElement("img");
        img.src = entry.url;
        img.alt = "";
        img.loading = "lazy";
        img.onerror = () => {
          const fb = document.createElement("div");
          fb.className = "pl-collage-cell-fallback";
          fb.textContent = entry.item.kind === "video" ? "🎬" : "♪";
          img.replaceWith(fb);
        };
        box.appendChild(img);
      }
    } else if (uniqueCovers.length === 1) {
      box.className = "pl-collage";
      const img = document.createElement("img");
      img.src = uniqueCovers[0].url;
      img.alt = "";
      img.loading = "lazy";
      img.onerror = () => {
        img.remove();
        box.textContent = kind === "video" ? "🎬" : "♫";
      };
      box.appendChild(img);
    } else {
      box.className = "pl-collage";
      box.textContent = kind === "video" ? "🎬" : "♫";
    }
    return box;
  }

  function renderActiveLibraryView() {
    if (els.playerNavStrip) {
      els.playerNavStrip.querySelectorAll("[data-player-tab]").forEach((btn) => {
        const active = btn.getAttribute("data-player-tab") === pState.activeSubtab;
        btn.classList.toggle("is-active", active);
        btn.setAttribute("aria-selected", String(active));
      });
    }

    const tab = pState.activeSubtab;
    if (tab === "home") renderHomeView();
    else if (tab === "songs") renderSongsView();
    else if (tab === "videos") renderVideosView();
    else if (tab === "folders") renderFolderExplorer();
    else if (tab === "albums") renderAlbumsView();
    else if (tab === "artists") renderArtistsView();
    else if (tab === "genres") renderGenresView();
    else if (tab === "playlists") renderPlaylistsTab();
  }

  function getSmartListsData() {
    const byPath = new Map(pState.library.map((i) => [i.path, i]));
    const mostPlayed = Object.entries(pState.playStats)
      .filter(([p, st]) => byPath.has(p) && (st?.count || 0) > 0)
      .sort((a, b) => (b[1].count || 0) - (a[1].count || 0))
      .slice(0, 50)
      .map(([p]) => byPath.get(p));
    const recentPlayed = Object.entries(pState.playStats)
      .filter(([p, st]) => byPath.has(p) && (st?.lastPlayed || 0) > 0)
      .sort((a, b) => (b[1].lastPlayed || 0) - (a[1].lastPlayed || 0))
      .slice(0, 20)
      .map(([p]) => byPath.get(p));
    const recentAdded = pState.library.slice().sort((a, b) => Number(b.mtime || 0) - Number(a.mtime || 0)).slice(0, 30);
    const favItems = pState.library.filter((i) => pState.favorites.has(i.path));
    return { mostPlayed, recentPlayed, recentAdded, favItems };
  }

  function renderHomeCarouselMediaCard(item, queueList, contextLabel, isVideoCard = false) {
    const card = document.createElement("button");
    card.type = "button";
    card.className = `home-card ${isVideoCard ? "home-card-video" : ""}`;
    const art = createThumbElement(item, "home-card-art", item.kind === "video" ? "🎬" : "♪");
    if (item.duration) {
      const badge = document.createElement("span");
      badge.className = "video-cinema-dur-pill";
      badge.textContent = formatTime(item.duration);
      art.appendChild(badge);
    }
    const title = document.createElement("strong");
    title.textContent = item.title || item.filename;
    const sub = document.createElement("span");
    sub.className = "home-card-sub";
    sub.textContent = item.artist || item.album || item.folder_group || item.ext;
    card.append(art, title, sub);
    card.addEventListener("click", () => playTrackItem(item, queueList, false, { context: contextLabel, openSheet: isVideoCard }));
    return card;
  }

  function renderHomeView() {
    const hr = new Date().getHours();
    if (els.homeGreetingTitle) {
      els.homeGreetingTitle.textContent = hr < 12 ? "Buenos días" : hr < 19 ? "Buenas tardes" : "Buenas noches";
    }
    const audioCount = pState.library.filter((i) => i.kind === "audio").length;
    const videoCount = pState.library.filter((i) => i.kind === "video").length;
    const totalPlays = Object.values(pState.playStats).reduce((acc, st) => acc + Number(st?.count || 0), 0);
    if (els.homeGreetingSub) {
      els.homeGreetingSub.textContent = pState.library.length
        ? `${audioCount} canciones · ${videoCount} videos · ${totalPlays} reproducciones`
        : "Importa o descarga tu música y videos para comenzar";
    }

    const q = pState.searchQuery.trim();
    if (els.homeSearchResultsSection) {
      if (q) {
        const matches = filteredLibraryItems("all", false);
        els.homeSearchResultsSection.hidden = false;
        els.homeSearchResultsList.innerHTML = "";
        if (matches.length) {
          matches.slice(0, 25).forEach((it) => els.homeSearchResultsList.appendChild(renderTrackRow(it, matches, null, "Búsqueda")));
        } else {
          els.homeSearchResultsList.innerHTML = '<div class="inset-row"><div class="inset-row-main"><span class="inset-row-title">Sin coincidencias</span><span class="inset-row-sub">Prueba otro título, artista o carpeta.</span></div></div>';
        }
      } else {
        els.homeSearchResultsSection.hidden = true;
      }
    }

    const { mostPlayed, recentPlayed, recentAdded, favItems } = getSmartListsData();
    const audioPool = pState.library.filter((i) => i.kind === "audio");
    const shufflePool = audioPool.length ? audioPool : pState.library;

    if (els.homeQuickShuffleCount) els.homeQuickShuffleCount.textContent = `${shufflePool.length} disponibles`;
    if (els.homeQuickFavCount) els.homeQuickFavCount.textContent = `${favItems.length} elemento${favItems.length === 1 ? "" : "s"}`;
    if (els.homeQuickMostCount) els.homeQuickMostCount.textContent = `${mostPlayed.length} pista${mostPlayed.length === 1 ? "" : "s"}`;
    if (els.homeQuickRecentCount) els.homeQuickRecentCount.textContent = `${recentAdded.length} pista${recentAdded.length === 1 ? "" : "s"}`;

    els.homeQuickShuffle.disabled = shufflePool.length === 0;
    els.homeQuickFavorites.disabled = favItems.length === 0;
    els.homeQuickMostPlayed.disabled = mostPlayed.length === 0;
    els.homeQuickRecentAdded.disabled = recentAdded.length === 0;

    els.homeQuickShuffle.onclick = () => {
      if (!shufflePool.length) return;
      pState.shuffle = true;
      els.playerShuffleBtn.classList.add("is-active");
      playTrackItem(shufflePool[Math.floor(Math.random() * shufflePool.length)], shufflePool, false, { context: "Aleatorio" });
    };
    els.homeQuickFavorites.onclick = () => {
      if (favItems.length) playTrackItem(favItems[0], favItems, false, { context: "Favoritas" });
    };
    els.homeQuickMostPlayed.onclick = () => {
      if (mostPlayed.length) playTrackItem(mostPlayed[0], mostPlayed, false, { context: "Más escuchadas" });
    };
    els.homeQuickRecentAdded.onclick = () => {
      if (recentAdded.length) playTrackItem(recentAdded[0], recentAdded, false, { context: "Recién añadidas" });
    };

    const hasAny = pState.library.length > 0;
    if (els.homeEmptyState) els.homeEmptyState.hidden = hasAny;

    // Carousel 1: Escuchado recientemente
    els.homeRecentPlayedSection.hidden = recentPlayed.length === 0;
    els.homeRecentPlayedCarousel.innerHTML = "";
    recentPlayed.slice(0, 14).forEach((item) => {
      els.homeRecentPlayedCarousel.appendChild(renderHomeCarouselMediaCard(item, recentPlayed, "Escuchado recientemente", item.kind === "video"));
    });

    // Carousel 2: Recién añadido
    els.homeRecentAddedSection.hidden = recentAdded.length === 0;
    els.homeRecentAddedCarousel.innerHTML = "";
    recentAdded.slice(0, 14).forEach((item) => {
      els.homeRecentAddedCarousel.appendChild(renderHomeCarouselMediaCard(item, recentAdded, "Recién añadido", false));
    });

    // Carousel 3: Tus videos (16:9)
    const videos = pState.library.filter((i) => i.kind === "video").sort((a, b) => Number(b.mtime || 0) - Number(a.mtime || 0));
    els.homeVideosSection.hidden = videos.length === 0;
    els.homeVideosCarousel.innerHTML = "";
    videos.slice(0, 12).forEach((vid) => {
      els.homeVideosCarousel.appendChild(renderHomeCarouselMediaCard(vid, videos, "Tus videos", true));
    });

    // Carousel 4: Álbumes
    const albumsMap = new Map();
    audioPool.forEach((item) => {
      const key = item.album || item.folder_group || "Sencillos";
      if (!albumsMap.has(key)) albumsMap.set(key, { key, title: key, artist: item.artist || "", items: [] });
      albumsMap.get(key).items.push(item);
    });
    const albumGroups = Array.from(albumsMap.values()).slice(0, 14);
    els.homeAlbumsSection.hidden = albumGroups.length === 0;
    els.homeAlbumsCarousel.innerHTML = "";
    albumGroups.forEach((alb) => {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "home-card";
      const covItem = alb.items.find((it) => it.has_cover) || alb.items[0];
      const art = createThumbElement(covItem, "home-card-art", "♫");
      const t = document.createElement("strong");
      t.textContent = alb.title;
      const s = document.createElement("span");
      s.className = "home-card-sub";
      s.textContent = `${alb.artist || "Álbum"} · ${alb.items.length}`;
      card.append(art, t, s);
      card.addEventListener("click", () => {
        pState.selectedAlbumKey = alb.key;
        switchSubtab("albums");
      });
      els.homeAlbumsCarousel.appendChild(card);
    });

    // Carousel 5: Artistas
    const artistsMap = new Map();
    audioPool.forEach((item) => {
      const parts = splitMultiValues(item.artist);
      const keys = parts.length ? parts : ["Artista desconocido"];
      keys.forEach((name) => {
        if (!artistsMap.has(name)) artistsMap.set(name, { key: name, name, items: [] });
        artistsMap.get(name).items.push(item);
      });
    });
    const artistGroups = Array.from(artistsMap.values()).slice(0, 14);
    els.homeArtistsSection.hidden = artistGroups.length === 0;
    els.homeArtistsCarousel.innerHTML = "";
    artistGroups.forEach((grp) => {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "home-card is-artist";
      const covItem = grp.items.find((it) => it.has_cover) || grp.items[0];
      const art = createThumbElement(covItem, "home-card-art", "🎤");
      const t = document.createElement("strong");
      t.textContent = grp.name;
      const s = document.createElement("span");
      s.className = "home-card-sub";
      s.textContent = `${grp.items.length} canción${grp.items.length === 1 ? "" : "es"}`;
      card.append(art, t, s);
      card.addEventListener("click", () => {
        pState.selectedArtistKey = grp.key;
        switchSubtab("artists");
      });
      els.homeArtistsCarousel.appendChild(card);
    });
  }

  function renderSongsView() {
    const onlyFav = pState.songsFilter === "favorites";
    const items = filteredLibraryItems("audio", onlyFav);
    if (els.songsFilterPills) {
      els.songsFilterPills.querySelectorAll("[data-songs-filter]").forEach((btn) => {
        btn.className = btn.getAttribute("data-songs-filter") === pState.songsFilter ? "apple-blue-pill" : "apple-secondary-pill";
      });
    }
    if (els.songsCountLabel) {
      els.songsCountLabel.textContent = `${items.length} canción${items.length === 1 ? "" : "es"}`;
    }
    els.playSongsAllBtn.disabled = items.length === 0;
    els.playSongsShuffleBtn.disabled = items.length === 0;
    els.playSongsAllBtn.onclick = () => items.length && playTrackItem(items[0], items, false, { context: onlyFav ? "Favoritas" : "Canciones" });
    els.playSongsShuffleBtn.onclick = () => {
      if (!items.length) return;
      pState.shuffle = true;
      els.playerShuffleBtn.classList.add("is-active");
      playTrackItem(items[Math.floor(Math.random() * items.length)], items, false, { context: "Canciones (Aleatorio)" });
    };

    els.libraryListGroup.hidden = items.length === 0;
    els.libraryEmptyState.hidden = items.length > 0;
    els.libraryList.innerHTML = "";
    items.forEach((item) => els.libraryList.appendChild(renderTrackRow(item, items, null, "Canciones")));
  }

  function renderVideosView() {
    const videos = filteredLibraryItems("video", false);
    if (els.videosCountLabel) {
      els.videosCountLabel.textContent = `${videos.length} video${videos.length === 1 ? "" : "s"}`;
    }
    els.playVideosAllBtn.disabled = videos.length === 0;
    els.playVideosShuffleBtn.disabled = videos.length === 0;
    els.playVideosAllBtn.onclick = () => videos.length && playTrackItem(videos[0], videos, false, { context: "Videos", openSheet: true });
    els.playVideosShuffleBtn.onclick = () => {
      if (!videos.length) return;
      pState.shuffle = true;
      els.playerShuffleBtn.classList.add("is-active");
      playTrackItem(videos[Math.floor(Math.random() * videos.length)], videos, false, { context: "Videos (Aleatorio)", openSheet: true });
    };

    els.videosEmptyState.hidden = videos.length > 0;
    els.videosCinemaGrid.hidden = videos.length === 0;
    els.videosCinemaGrid.innerHTML = "";

    videos.forEach((item) => {
      const card = document.createElement("div");
      card.className = "video-cinema-card";
      card.dataset.trackPath = item.path || "";
      if (pState.currentTrack && pState.currentTrack.path === item.path) card.classList.add("is-playing");

      const thumbBtn = document.createElement("button");
      thumbBtn.type = "button";
      thumbBtn.className = "video-cinema-thumb-btn";
      const covUrl = coverUrlFor(item);
      if (covUrl) {
        const img = document.createElement("img");
        img.src = covUrl;
        img.alt = "";
        img.loading = "lazy";
        img.onerror = () => {
          img.remove();
          const fb = document.createElement("span");
          fb.className = "video-cinema-fallback";
          fb.textContent = "🎬";
          thumbBtn.prepend(fb);
        };
        thumbBtn.appendChild(img);
      } else {
        const fb = document.createElement("span");
        fb.className = "video-cinema-fallback";
        fb.textContent = "🎬";
        thumbBtn.appendChild(fb);
      }

      const playOverlay = document.createElement("span");
      playOverlay.className = "video-cinema-play-overlay";
      playOverlay.textContent = "▶";
      thumbBtn.appendChild(playOverlay);

      const extPill = document.createElement("span");
      extPill.className = "video-cinema-ext-pill";
      extPill.textContent = item.ext || "VIDEO";
      thumbBtn.appendChild(extPill);

      if (item.duration) {
        const durPill = document.createElement("span");
        durPill.className = "video-cinema-dur-pill";
        durPill.textContent = formatTime(item.duration);
        thumbBtn.appendChild(durPill);
      }
      thumbBtn.addEventListener("click", () => playTrackItem(item, videos, false, { context: "Videos", openSheet: true }));

      const footer = document.createElement("div");
      footer.className = "video-cinema-footer";

      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "video-cinema-copy";
      const metaLine = [item.folder_group || "Video local", item.size ? formatBytes(item.size) : ""].filter(Boolean).join(" · ");
      copy.innerHTML = `<strong>${escapeHtml(item.title || item.filename)}</strong><span>${escapeHtml(metaLine)}</span>`;
      copy.addEventListener("click", () => playTrackItem(item, videos, false, { context: "Videos", openSheet: true }));

      const moreBtn = document.createElement("button");
      moreBtn.type = "button";
      moreBtn.className = "track-more-btn";
      moreBtn.textContent = "⋯";
      moreBtn.title = "Más opciones";
      moreBtn.addEventListener("click", () => openTrackActionSheet(item));

      footer.append(copy, moreBtn);
      card.append(thumbBtn, footer);
      els.videosCinemaGrid.appendChild(card);
    });
  }

  function renderFolderExplorer() {
    const baseItems = filteredLibraryItems("all", false);
    if (!baseItems.length) {
      els.folderBrowserView.hidden = true;
      if (els.foldersEmptyState) els.foldersEmptyState.hidden = false;
      return;
    }
    els.folderBrowserView.hidden = false;
    if (els.foldersEmptyState) els.foldersEmptyState.hidden = true;

    const prefix = pState.currentFolderPath;
    const prefixSegs = prefix ? prefix.split("/").filter(Boolean) : [];

    els.folderBreadcrumbs.innerHTML = "";
    const homeCrumb = document.createElement("button");
    homeCrumb.type = "button";
    homeCrumb.className = `crumb-btn ${prefixSegs.length === 0 ? "is-current" : ""}`;
    homeCrumb.textContent = "Raíz";
    homeCrumb.addEventListener("click", () => {
      pState.currentFolderPath = "";
      renderFolderExplorer();
    });
    els.folderBreadcrumbs.appendChild(homeCrumb);

    let accPath = "";
    prefixSegs.forEach((seg, i) => {
      const sep = document.createElement("span");
      sep.className = "crumb-sep";
      sep.textContent = "›";
      els.folderBreadcrumbs.appendChild(sep);

      accPath = accPath ? `${accPath}/${seg}` : seg;
      const target = accPath;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `crumb-btn ${i === prefixSegs.length - 1 ? "is-current" : ""}`;
      btn.textContent = seg;
      btn.addEventListener("click", () => {
        pState.currentFolderPath = target;
        renderFolderExplorer();
      });
      els.folderBreadcrumbs.appendChild(btn);
    });

    const childFolders = new Map();
    const directFiles = [];
    const recursiveFiles = [];

    baseItems.forEach((item) => {
      const rawFp = String(item.folder_path || item.folder_group || "!Download").replace(/\\/g, "/");
      const segs = rawFp.split("/").filter(Boolean);
      const matchesPrefix = prefixSegs.every((s, idx) => segs[idx] === s);
      if (!matchesPrefix) return;

      recursiveFiles.push(item);
      if (segs.length === prefixSegs.length) directFiles.push(item);
      else {
        const nextFolderName = segs[prefixSegs.length];
        const nextPath = [...prefixSegs, nextFolderName].join("/");
        if (!childFolders.has(nextPath)) childFolders.set(nextPath, { name: nextFolderName, path: nextPath, items: [] });
        childFolders.get(nextPath).items.push(item);
      }
    });

    const audioInFolder = recursiveFiles.filter((it) => it.kind === "audio");
    const folderLabel = prefixSegs[prefixSegs.length - 1] || "Carpetas";
    els.playFolderAllBtn.hidden = recursiveFiles.length === 0;
    els.playFolderShuffleBtn.hidden = recursiveFiles.length === 0;
    els.batchTagFolderBtn.hidden = audioInFolder.length < 1 || prefixSegs.length === 0;
    els.playFolderAllBtn.onclick = () => playTrackItem(recursiveFiles[0], recursiveFiles, false, { context: folderLabel });
    els.playFolderShuffleBtn.onclick = () => {
      pState.shuffle = true;
      els.playerShuffleBtn.classList.add("is-active");
      playTrackItem(recursiveFiles[Math.floor(Math.random() * recursiveFiles.length)], recursiveFiles, false, { context: folderLabel });
    };
    els.batchTagFolderBtn.onclick = () => openBatchMetadataModal(audioInFolder, folderLabel);

    els.folderCardsGrid.innerHTML = "";
    Array.from(childFolders.values())
      .sort((a, b) => a.name.localeCompare(b.name))
      .forEach((folder) => {
        const card = document.createElement("button");
        card.type = "button";
        card.className = "folder-card";
        const thumb = document.createElement("div");
        thumb.className = "folder-card-thumb";
        const covItem = folder.items.find((it) => it.has_cover || it.kind === "video");
        if (covItem) {
          const img = document.createElement("img");
          img.src = coverUrlFor(covItem);
          img.alt = "";
          img.loading = "lazy";
          img.onerror = () => { img.remove(); thumb.textContent = "📁"; };
          thumb.appendChild(img);
        } else {
          thumb.textContent = "📁";
        }
        const copy = document.createElement("div");
        copy.className = "folder-card-copy";
        copy.innerHTML = `<strong>${escapeHtml(folder.name)}</strong><span>${folder.items.length} elemento${folder.items.length === 1 ? "" : "s"}</span>`;
        card.append(thumb, copy);
        card.addEventListener("click", () => {
          pState.currentFolderPath = folder.path;
          renderFolderExplorer();
        });
        els.folderCardsGrid.appendChild(card);
      });

    els.folderTracksGroup.hidden = directFiles.length === 0;
    els.folderTracksList.innerHTML = "";
    directFiles.forEach((item) => els.folderTracksList.appendChild(renderTrackRow(item, recursiveFiles, null, folderLabel)));
  }

  function renderAlbumsView() {
    const items = filteredLibraryItems("all", false);
    const albums = new Map();
    items.forEach((item) => {
      if (item.kind !== "audio" && !item.album) return;
      const key = item.album || item.folder_group || "Sencillos";
      if (!albums.has(key)) albums.set(key, { key, title: key, artist: item.artist || "", items: [] });
      const grp = albums.get(key);
      grp.items.push(item);
      if (!grp.artist && item.artist) grp.artist = item.artist;
    });

    if (albums.size === 0) {
      els.albumsCardsGrid.hidden = true;
      els.albumDetailView.hidden = true;
      if (els.albumsEmptyState) els.albumsEmptyState.hidden = false;
      return;
    }
    if (els.albumsEmptyState) els.albumsEmptyState.hidden = true;

    if (pState.selectedAlbumKey && albums.has(pState.selectedAlbumKey)) {
      const alb = albums.get(pState.selectedAlbumKey);
      const covItem = alb.items.find((it) => it.has_cover) || alb.items[0];
      els.albumsCardsGrid.hidden = true;
      els.albumDetailView.hidden = false;
      els.albumDetailTitle.textContent = alb.title;
      els.albumDetailSub.textContent = `${alb.artist || "Varios artistas"} · ${alb.items.length} pista${alb.items.length === 1 ? "" : "s"}`;
      applyDetailHeroBanner(els.albumHeroBg, els.albumHeroImg, els.albumHeroFallback, covItem, "♫");
      els.albumTracksList.innerHTML = "";
      alb.items.forEach((t, idx) => els.albumTracksList.appendChild(renderTrackRow(t, alb.items, idx + 1, alb.title)));
      els.playAlbumAllBtn.onclick = () => playTrackItem(alb.items[0], alb.items, false, { context: alb.title });
      els.playAlbumShuffleBtn.onclick = () => {
        pState.shuffle = true;
        els.playerShuffleBtn.classList.add("is-active");
        playTrackItem(alb.items[Math.floor(Math.random() * alb.items.length)], alb.items, false, { context: alb.title });
      };
      els.batchTagAlbumBtn.onclick = () => openBatchMetadataModal(alb.items.filter((i) => i.kind === "audio"), alb.title);
      return;
    }

    pState.selectedAlbumKey = null;
    els.albumDetailView.hidden = true;
    els.albumsCardsGrid.hidden = false;
    els.albumsCardsGrid.innerHTML = "";

    Array.from(albums.values())
      .sort((a, b) => a.title.localeCompare(b.title))
      .forEach((alb) => {
        const card = document.createElement("button");
        card.type = "button";
        card.className = "album-card";
        const covItem = alb.items.find((it) => it.has_cover);
        const art = createThumbElement(covItem, "album-card-art", "♫");
        const t = document.createElement("strong");
        t.textContent = alb.title;
        const s = document.createElement("span");
        s.textContent = `${alb.artist || "Álbum"} · ${alb.items.length}`;
        card.append(art, t, s);
        card.addEventListener("click", () => {
          pState.selectedAlbumKey = alb.key;
          renderAlbumsView();
        });
        els.albumsCardsGrid.appendChild(card);
      });
  }

  function renderArtistsView() {
    const items = filteredLibraryItems("all", false);
    const artists = new Map();
    items.forEach((item) => {
      if (item.kind !== "audio" && !item.artist) return;
      const parts = splitMultiValues(item.artist);
      const keys = parts.length ? parts : ["Artista desconocido"];
      keys.forEach((name) => {
        if (!artists.has(name)) artists.set(name, { key: name, name, items: [] });
        artists.get(name).items.push(item);
      });
    });

    if (artists.size === 0) {
      els.artistsCardsGrid.hidden = true;
      els.artistDetailView.hidden = true;
      if (els.artistsEmptyState) els.artistsEmptyState.hidden = false;
      return;
    }
    if (els.artistsEmptyState) els.artistsEmptyState.hidden = true;

    if (pState.selectedArtistKey && artists.has(pState.selectedArtistKey)) {
      const group = artists.get(pState.selectedArtistKey);
      const covItem = group.items.find((it) => it.has_cover) || group.items[0];
      els.artistsCardsGrid.hidden = true;
      els.artistDetailView.hidden = false;
      els.artistDetailTitle.textContent = group.name;
      els.artistDetailSub.textContent = `${group.items.length} canción${group.items.length === 1 ? "" : "es"}`;
      applyDetailHeroBanner(els.artistHeroBg, els.artistHeroImg, els.artistHeroFallback, covItem, "🎤");
      els.artistTracksList.innerHTML = "";
      group.items.forEach((t, idx) => els.artistTracksList.appendChild(renderTrackRow(t, group.items, idx + 1, group.name)));
      els.playArtistAllBtn.onclick = () => playTrackItem(group.items[0], group.items, false, { context: group.name });
      els.playArtistShuffleBtn.onclick = () => {
        pState.shuffle = true;
        els.playerShuffleBtn.classList.add("is-active");
        playTrackItem(group.items[Math.floor(Math.random() * group.items.length)], group.items, false, { context: group.name });
      };
      return;
    }

    pState.selectedArtistKey = null;
    els.artistDetailView.hidden = true;
    els.artistsCardsGrid.hidden = false;
    els.artistsCardsGrid.innerHTML = "";

    Array.from(artists.values())
      .sort((a, b) => a.name.localeCompare(b.name))
      .forEach((grp) => {
        const card = document.createElement("button");
        card.type = "button";
        card.className = "album-card is-artist";
        const covItem = grp.items.find((it) => it.has_cover);
        const art = createThumbElement(covItem, "album-card-art", "🎤");
        const t = document.createElement("strong");
        t.textContent = grp.name;
        const s = document.createElement("span");
        s.textContent = `${grp.items.length} canción${grp.items.length === 1 ? "" : "es"}`;
        card.append(art, t, s);
        card.addEventListener("click", () => {
          pState.selectedArtistKey = grp.key;
          renderArtistsView();
        });
        els.artistsCardsGrid.appendChild(card);
      });
  }

  function renderGenresView() {
    const items = filteredLibraryItems("all", false);
    if (!items.length) {
      els.genresCardsGrid.hidden = true;
      els.genreDetailView.hidden = true;
      if (els.genresEmptyState) els.genresEmptyState.hidden = false;
      return;
    }
    if (els.genresEmptyState) els.genresEmptyState.hidden = true;

    const genres = new Map();
    items.forEach((item) => {
      const parts = splitMultiValues(item.genre);
      const keys = parts.length ? parts : [item.kind === "video" ? "Videos" : "Sin género"];
      keys.forEach((gName) => {
        if (!genres.has(gName)) genres.set(gName, { key: gName, name: gName, items: [] });
        genres.get(gName).items.push(item);
      });
    });

    if (pState.selectedGenreKey && genres.has(pState.selectedGenreKey)) {
      const grp = genres.get(pState.selectedGenreKey);
      const covItem = grp.items.find((it) => it.has_cover || it.kind === "video");
      els.genresCardsGrid.hidden = true;
      els.genreDetailView.hidden = false;
      els.genreDetailTitle.textContent = grp.name;
      els.genreDetailSub.textContent = `${grp.items.length} elemento${grp.items.length === 1 ? "" : "s"}`;
      applyDetailHeroBanner(els.genreHeroBg, null, null, covItem, "🏷️");
      els.genreTracksList.innerHTML = "";
      grp.items.forEach((t) => els.genreTracksList.appendChild(renderTrackRow(t, grp.items, null, grp.name)));
      els.playGenreAllBtn.onclick = () => playTrackItem(grp.items[0], grp.items, false, { context: grp.name });
      els.playGenreShuffleBtn.onclick = () => {
        pState.shuffle = true;
        els.playerShuffleBtn.classList.add("is-active");
        playTrackItem(grp.items[Math.floor(Math.random() * grp.items.length)], grp.items, false, { context: grp.name });
      };
      return;
    }

    pState.selectedGenreKey = null;
    els.genreDetailView.hidden = true;
    els.genresCardsGrid.hidden = false;
    els.genresCardsGrid.innerHTML = "";

    Array.from(genres.values())
      .sort((a, b) => a.name.localeCompare(b.name))
      .forEach((grp) => {
        const card = document.createElement("button");
        card.type = "button";
        card.className = "smart-pl-card";
        card.innerHTML = `<span class="smart-pl-icon">🏷️</span><strong>${escapeHtml(grp.name)}</strong><span>${grp.items.length} elementos</span>`;
        card.addEventListener("click", () => {
          pState.selectedGenreKey = grp.key;
          renderGenresView();
        });
        els.genresCardsGrid.appendChild(card);
      });
  }

  function renderSmartPlaylists() {
    if (!els.smartPlaylistsGrid) return;
    const totalPlays = Object.values(pState.playStats).reduce((acc, st) => acc + Number(st?.count || 0), 0);
    if (els.listeningStatsSummary) {
      els.listeningStatsSummary.textContent = `${totalPlays} reproducciones totales`;
    }
    const { mostPlayed, recentPlayed, recentAdded, favItems } = getSmartListsData();
    const defs = [
      { icon: "🔥", title: "Más escuchadas", items: mostPlayed },
      { icon: "🕘", title: "Escuchadas recientemente", items: recentPlayed },
      { icon: "✨", title: "Añadidas recientemente", items: recentAdded },
      { icon: "♥", title: "Tus favoritas", items: favItems },
    ];

    els.smartPlaylistsGrid.innerHTML = "";
    defs.forEach((def) => {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "smart-pl-card";
      card.disabled = def.items.length === 0;
      card.innerHTML = `<span class="smart-pl-icon">${def.icon}</span><strong>${def.title}</strong><span>${def.items.length} elementos</span>`;
      card.addEventListener("click", () => {
        if (def.items.length) playTrackItem(def.items[0], def.items, false, { context: def.title });
      });
      els.smartPlaylistsGrid.appendChild(card);
    });
  }

  async function importExternalFiles(openTaggerAfter = false) {
    if (window.pywebview && window.pywebview.api && typeof window.pywebview.api.select_media_files === "function") {
      try {
        const chosen = await window.pywebview.api.select_media_files();
        if (!Array.isArray(chosen) || chosen.length === 0) return;
        const resp = await fetch("/api/library/register", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ paths: chosen }),
        });
        const data = await resp.json().catch(() => ({}));
        await refreshLibrary();
        const added = Array.isArray(data.added) ? data.added : [];
        if (openTaggerAfter && added.length > 0) {
          const firstAudio = added.find((a) => a.kind === "audio");
          if (firstAudio) openMetadataModal(firstAudio);
        }
      } catch {}
      return;
    }
    pState.metaOpenTagOnImport = openTaggerAfter;
    els.importMediaInput.value = "";
    els.importMediaInput.click();
  }

  async function handleFileInputUpload(fileList) {
    const files = Array.from(fileList || []);
    if (!files.length) return;
    let firstAudio = null;
    for (const file of files) {
      try {
        const resp = await fetch("/api/library/upload", {
          method: "POST",
          headers: {
            "X-Filename": encodeURIComponent(file.name),
            "Content-Type": file.type || "application/octet-stream",
          },
          body: file,
        });
        const data = await resp.json().catch(() => ({}));
        if (resp.ok && data.item && data.item.kind === "audio" && !firstAudio) firstAudio = data.item;
      } catch {}
    }
    await refreshLibrary();
    if (pState.metaOpenTagOnImport && firstAudio) {
      pState.metaOpenTagOnImport = false;
      openMetadataModal(firstAudio);
    }
    pState.metaOpenTagOnImport = false;
  }

  // =========================================================================
  // Playlists (2x2 Collage Covers, .m3u8 export/import) & Queue Sheet
  // =========================================================================
  function renderPlaylistsTab() {
    renderSmartPlaylists();
    els.customPlaylistsList.innerHTML = "";
    if (!pState.playlists.length) {
      const emptyCard = document.createElement("div");
      emptyCard.className = "apple-card";
      emptyCard.style.padding = "14px";
      emptyCard.style.gridColumn = "1 / -1";
      emptyCard.innerHTML = '<div class="inset-row-main"><span class="inset-row-title">Aún no tienes listas personalizadas</span><span class="inset-row-sub">Crea una lista de Audio, Video o Mixta arriba, o importa un .m3u.</span></div>';
      els.customPlaylistsList.appendChild(emptyCard);
    } else {
      pState.playlists.forEach((pl) => {
        const tracks = resolvePlaylistTracks(pl);
        const card = document.createElement("button");
        card.type = "button";
        card.className = "playlist-grid-card";
        if (pl.id === pState.selectedPlaylistId) card.classList.add("is-selected");
        const art = buildPlaylistArtElement(tracks, pl.kind);
        const title = document.createElement("strong");
        title.textContent = pl.name;
        const kindLabel = pl.kind === "video" ? "Video" : pl.kind === "audio" ? "Audio" : "Mixta";
        const sub = document.createElement("span");
        sub.textContent = `${kindLabel} · ${(pl.items || []).length} elemento${(pl.items || []).length === 1 ? "" : "s"}`;
        card.append(art, title, sub);
        card.addEventListener("click", () => {
          pState.selectedPlaylistId = pl.id;
          renderPlaylistsTab();
          els.playlistDetailView.scrollIntoView({ behavior: "smooth", block: "nearest" });
        });
        els.customPlaylistsList.appendChild(card);
      });
    }

    const activePl = pState.playlists.find((p) => p.id === pState.selectedPlaylistId) || null;
    els.playlistDetailView.hidden = !activePl;
    if (activePl) renderPlaylistDetail(activePl);

    const groups = new Map();
    pState.library.forEach((item) => {
      if (item.source === "downloaded" && item.folder_group) {
        if (!groups.has(item.folder_group)) groups.set(item.folder_group, []);
        groups.get(item.folder_group).push(item);
      }
    });
    els.folderCollectionsSection.hidden = groups.size === 0;
    els.folderCollectionsList.innerHTML = "";
    groups.forEach((groupItems, groupName) => {
      const sorted = groupItems.slice().sort((a, b) => a.filename.localeCompare(b.filename));
      const row = document.createElement("div");
      row.className = "inset-row";
      const main = document.createElement("div");
      main.className = "inset-row-main";
      main.innerHTML = `<span class="inset-row-title">${escapeHtml(groupName)}</span><span class="inset-row-sub">${sorted.length} elementos guardados en carpeta</span>`;
      const playBtn = document.createElement("button");
      playBtn.type = "button";
      playBtn.className = "apple-blue-pill";
      playBtn.textContent = "Reproducir";
      playBtn.addEventListener("click", () => playTrackItem(sorted[0], sorted, false, { context: groupName }));
      row.append(main, playBtn);
      els.folderCollectionsList.appendChild(row);
    });
  }

  function resolvePlaylistTracks(pl) {
    const byPath = new Map(pState.library.map((i) => [i.path, i]));
    return (pl.items || []).map((p) => byPath.get(p)).filter(Boolean);
  }

  function renderPlaylistDetail(pl) {
    const tracks = resolvePlaylistTracks(pl);
    els.playlistDetailTitle.textContent = pl.name;
    const kindLabel = pl.kind === "video" ? "Video" : pl.kind === "audio" ? "Audio" : "Mixta";
    if (els.playlistDetailSub) {
      els.playlistDetailSub.textContent = `${kindLabel} · ${tracks.length} elemento${tracks.length === 1 ? "" : "s"}`;
    }
    const covItem = tracks.find((it) => it.has_cover || it.kind === "video");
    applyDetailHeroBanner(els.playlistHeroBg, null, null, covItem, "♫");
    if (els.playlistHeroArt) {
      els.playlistHeroArt.innerHTML = "";
      els.playlistHeroArt.appendChild(buildPlaylistArtElement(tracks, pl.kind));
    }

    els.playlistDetailItems.innerHTML = "";

    if (!tracks.length) {
      const empty = document.createElement("div");
      empty.className = "inset-row";
      empty.innerHTML = '<div class="inset-row-main"><span class="inset-row-title">Lista vacía</span><span class="inset-row-sub">Usa el menú ⋯ en cualquier canción o video y elige "Agregar a lista".</span></div>';
      els.playlistDetailItems.appendChild(empty);
      return;
    }

    tracks.forEach((item, idx) => {
      const row = document.createElement("div");
      row.className = "inset-row";
      const idxPill = document.createElement("span");
      idxPill.className = "playlist-index-pill";
      idxPill.textContent = String(idx + 1);

      const main = document.createElement("button");
      main.type = "button";
      main.className = "inset-row-main library-row-main-btn";
      const t = document.createElement("span");
      t.className = "inset-row-title";
      t.textContent = item.title || item.filename;
      const s = document.createElement("span");
      s.className = "inset-row-sub";
      s.textContent = [item.artist, item.ext, item.duration ? formatTime(item.duration) : ""].filter(Boolean).join(" · ");
      main.append(t, s);
      main.addEventListener("click", () => playTrackItem(item, tracks, false, { context: pl.name }));

      const acts = document.createElement("div");
      acts.className = "library-row-actions";
      if (idx > 0) {
        const up = document.createElement("button");
        up.type = "button";
        up.className = "circle-action-outline";
        up.textContent = "↑";
        up.addEventListener("click", () => reorderPlaylistItem(pl, idx, idx - 1));
        acts.appendChild(up);
      }
      if (idx < tracks.length - 1) {
        const down = document.createElement("button");
        down.type = "button";
        down.className = "circle-action-outline";
        down.textContent = "↓";
        down.addEventListener("click", () => reorderPlaylistItem(pl, idx, idx + 1));
        acts.appendChild(down);
      }
      const rem = document.createElement("button");
      rem.type = "button";
      rem.className = "circle-action-outline";
      rem.textContent = "✕";
      rem.addEventListener("click", () => removePlaylistItem(pl, idx));
      acts.appendChild(rem);

      row.append(idxPill, main, acts);
      els.playlistDetailItems.appendChild(row);
    });
  }

  async function reorderPlaylistItem(pl, fromIdx, toIdx) {
    const next = (pl.items || []).slice();
    const [moved] = next.splice(fromIdx, 1);
    next.splice(toIdx, 0, moved);
    await updatePlaylistRemote(pl.id, { items: next });
  }

  async function removePlaylistItem(pl, idx) {
    const next = (pl.items || []).slice();
    next.splice(idx, 1);
    await updatePlaylistRemote(pl.id, { items: next });
  }

  async function updatePlaylistRemote(id, patch) {
    const resp = await fetch(`/api/library/playlists/${encodeURIComponent(id)}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(patch),
    });
    if (resp.ok) await refreshLibrary();
  }

  function exportPlaylistM3u(pl) {
    const tracks = resolvePlaylistTracks(pl);
    if (!tracks.length) return;
    const lines = ["#EXTM3U", `#PLAYLIST:${pl.name}`];
    tracks.forEach((tr) => {
      const dur = Math.round(tr.duration || -1);
      const label = [tr.artist, tr.title || tr.filename].filter(Boolean).join(" - ");
      lines.push(`#EXTINF:${dur},${label}`);
      lines.push(tr.path);
    });
    const blob = new Blob([lines.join("\n") + "\n"], { type: "audio/x-mpegurl;charset=utf-8" });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = `${pl.name.replace(/[^\w\s-]/g, "_").trim() || "playlist"}.m3u8`;
    document.body.appendChild(a);
    a.click();
    a.remove();
  }

  async function importM3uFile(file) {
    if (!file) return;
    const text = await file.text();
    const lines = text.replace(/\r\n/g, "\n").split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
    const byPath = new Map(pState.library.map((i) => [i.path.toLowerCase(), i.path]));
    const byName = new Map(pState.library.map((i) => [i.filename.toLowerCase(), i.path]));
    const matched = [];
    lines.forEach((entry) => {
      const norm = entry.toLowerCase();
      const base = entry.split(/[\\/]/).pop().toLowerCase();
      const found = byPath.get(norm) || byName.get(base);
      if (found && !matched.includes(found)) matched.push(found);
    });
    const name = file.name.replace(/\.(m3u8?|txt)$/i, "") || "Lista importada";
    const resp = await fetch("/api/library/playlists", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name, kind: "mixed", items: matched }),
    });
    if (resp.ok) {
      const data = await resp.json();
      pState.selectedPlaylistId = data.playlist?.id || null;
      await refreshLibrary();
    }
  }

  function moveQueueItem(fromIdx, toIdx) {
    if (fromIdx === toIdx || fromIdx < 0 || toIdx < 0 || fromIdx >= pState.queue.length || toIdx >= pState.queue.length) return;
    const [moved] = pState.queue.splice(fromIdx, 1);
    pState.queue.splice(toIdx, 0, moved);
    if (pState.queueIndex === fromIdx) {
      pState.queueIndex = toIdx;
    } else if (fromIdx < pState.queueIndex && toIdx >= pState.queueIndex) {
      pState.queueIndex -= 1;
    } else if (fromIdx > pState.queueIndex && toIdx <= pState.queueIndex) {
      pState.queueIndex += 1;
    }
  }

  function openQueueModal() {
    els.queueList.innerHTML = "";
    const q = pState.queue.length ? pState.queue : [];
    els.queueCountSub.textContent = `${q.length} elemento${q.length === 1 ? "" : "s"} en cola`;
    if (!q.length) {
      els.queueList.innerHTML = '<div class="inset-row"><div class="inset-row-main"><span class="inset-row-title">Cola vacía</span><span class="inset-row-sub">Reproduce una pista o carpeta para llenar la cola.</span></div></div>';
    } else {
      let dragSrcIdx = null;
      q.forEach((item, idx) => {
        const row = document.createElement("div");
        row.className = "inset-row";
        row.draggable = true;
        if (idx === pState.queueIndex) row.classList.add("is-selected");

        row.addEventListener("dragstart", (e) => {
          dragSrcIdx = idx;
          row.classList.add("is-dragging");
          if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
        });
        row.addEventListener("dragend", () => {
          row.classList.remove("is-dragging");
          els.queueList.querySelectorAll(".is-drag-over").forEach((el) => el.classList.remove("is-drag-over"));
        });
        row.addEventListener("dragover", (e) => {
          e.preventDefault();
          if (dragSrcIdx !== null && dragSrcIdx !== idx) row.classList.add("is-drag-over");
        });
        row.addEventListener("dragleave", () => row.classList.remove("is-drag-over"));
        row.addEventListener("drop", (e) => {
          e.preventDefault();
          row.classList.remove("is-drag-over");
          if (dragSrcIdx !== null && dragSrcIdx !== idx) {
            moveQueueItem(dragSrcIdx, idx);
            openQueueModal();
            renderVideoUpNextDrawer();
          }
          dragSrcIdx = null;
        });

        const dragHandle = document.createElement("span");
        dragHandle.className = "queue-drag-handle";
        dragHandle.textContent = "⋮⋮";
        dragHandle.title = "Arrastra para reordenar";

        const thumb = createThumbElement(item, "queue-item-thumb", item.kind === "video" ? "🎬" : (idx === pState.queueIndex ? "▶" : "♪"));

        const main = document.createElement("button");
        main.type = "button";
        main.className = "inset-row-main library-row-main-btn";
        main.innerHTML = `<span class="inset-row-title">${escapeHtml(item.title || item.filename)}</span><span class="inset-row-sub">${escapeHtml([item.artist, item.ext, item.duration ? formatTime(item.duration) : ""].filter(Boolean).join(" · "))}</span>`;
        main.addEventListener("click", () => {
          playTrackItem(item, q);
          openQueueModal();
        });

        const acts = document.createElement("div");
        acts.className = "library-row-actions";
        if (idx > 0) {
          const up = document.createElement("button");
          up.type = "button";
          up.className = "circle-action-outline";
          up.textContent = "↑";
          up.addEventListener("click", () => {
            moveQueueItem(idx, idx - 1);
            openQueueModal();
            renderVideoUpNextDrawer();
          });
          acts.appendChild(up);
        }
        if (idx < q.length - 1) {
          const down = document.createElement("button");
          down.type = "button";
          down.className = "circle-action-outline";
          down.textContent = "↓";
          down.addEventListener("click", () => {
            moveQueueItem(idx, idx + 1);
            openQueueModal();
            renderVideoUpNextDrawer();
          });
          acts.appendChild(down);
        }
        const rm = document.createElement("button");
        rm.type = "button";
        rm.className = "circle-action-outline";
        rm.textContent = "✕";
        rm.addEventListener("click", () => {
          pState.queue.splice(idx, 1);
          if (idx < pState.queueIndex) pState.queueIndex -= 1;
          openQueueModal();
          renderVideoUpNextDrawer();
        });
        acts.appendChild(rm);
        row.append(dragHandle, thumb, main, acts);
        els.queueList.appendChild(row);
      });
    }
    els.queueModal.hidden = false;
  }

  function openTrackInfoModal(targetItem = null) {
    const item = targetItem && targetItem.path ? targetItem : pState.currentTrack;
    if (!item) return;
    els.trackInfoSub.textContent = item.title || item.filename;
    const covUrl = coverUrlFor(item);
    if (els.trackInfoThumb && els.trackInfoFallback) {
      if (covUrl) {
        els.trackInfoThumb.onerror = () => {
          els.trackInfoThumb.hidden = true;
          els.trackInfoFallback.textContent = item.kind === "video" ? "🎬" : "♪";
          els.trackInfoFallback.hidden = false;
        };
        els.trackInfoThumb.src = covUrl;
        els.trackInfoThumb.hidden = false;
        els.trackInfoFallback.hidden = true;
      } else {
        els.trackInfoThumb.hidden = true;
        els.trackInfoFallback.textContent = item.kind === "video" ? "🎬" : "♪";
        els.trackInfoFallback.hidden = false;
      }
    }

    if (els.trackInfoChips) {
      els.trackInfoChips.innerHTML = "";
      [item.ext, item.codec, item.bitrate ? `${item.bitrate} kbps` : null, item.duration ? formatTime(item.duration) : null]
        .filter(Boolean)
        .forEach((chipText, idx) => {
          const span = document.createElement("span");
          span.className = idx === 0 ? "sheet-chip sheet-chip-accent" : "sheet-chip";
          span.textContent = chipText;
          els.trackInfoChips.appendChild(span);
        });
    }

    const stats = pState.playStats[item.path] || { count: 0 };
    const rows = [
      ["Archivo", item.filename],
      ["Artista", item.artist || "-"],
      ["Álbum", item.album || item.folder_group || "-"],
      ["Carpeta", item.folder_path || item.folder_group || "-"],
      ["Formato", [item.ext, item.codec].filter(Boolean).join(" / ")],
      ["Duración", item.duration ? formatTime(item.duration) : "Desconocida"],
      ["Bitrate", item.bitrate ? `${item.bitrate} kbps` : "Variable / N/D"],
      ["Tamaño", formatBytes(item.size)],
      ["Reproducciones", String(stats.count || 0)],
      ["Ruta", item.path],
    ];
    els.trackInfoGrid.innerHTML = "";
    rows.forEach(([label, val]) => {
      const box = document.createElement("div");
      box.className = "spec-row";
      const lbl = document.createElement("span");
      lbl.className = "spec-label";
      lbl.textContent = label;
      const valEl = document.createElement("strong");
      valEl.className = "spec-value";
      valEl.textContent = val || "-";
      box.append(lbl, valEl);
      els.trackInfoGrid.appendChild(box);
    });
    els.trackInfoModal.hidden = false;
  }

  // =========================================================================
  // Video Subtitles Engine (.vtt / .srt + Live SpeechRecognition + AI) & Up-Next
  // =========================================================================
  function parseTimestampSec(tsStr) {
    const cleaned = String(tsStr || "").trim().replace(",", ".");
    const parts = cleaned.split(":");
    if (parts.length === 3) {
      return (Number(parts[0]) || 0) * 3600 + (Number(parts[1]) || 0) * 60 + (Number(parts[2]) || 0);
    }
    if (parts.length === 2) {
      return (Number(parts[0]) || 0) * 60 + (Number(parts[1]) || 0);
    }
    return 0;
  }

  function parseVttOrSrtCues(rawText) {
    const lines = String(rawText || "").replace(/\r\n/g, "\n").split("\n");
    const cues = [];
    const timeRe = /(\d{1,2}:\d{2}(?::\d{2})?[.,]\d{3})\s*-->\s*(\d{1,2}:\d{2}(?::\d{2})?[.,]\d{3})/;
    for (let i = 0; i < lines.length; i++) {
      const m = lines[i].match(timeRe);
      if (!m) continue;
      const start = parseTimestampSec(m[1]);
      const end = parseTimestampSec(m[2]);
      const textLines = [];
      let j = i + 1;
      while (j < lines.length && lines[j].trim() !== "") {
        textLines.push(lines[j].replace(/<[^>]+>/g, "").trim());
        j++;
      }
      const txt = textLines.filter(Boolean).join("\n");
      if (txt) cues.push({ start, end, text: txt });
      i = j;
    }
    return cues;
  }

  function setSubtitleOverlayText(text) {
    if (!els.videoSubtitleOverlay || !els.videoSubtitleText) return;
    if (!text) {
      els.videoSubtitleOverlay.hidden = true;
      els.videoSubtitleText.textContent = "";
    } else {
      els.videoSubtitleText.textContent = text;
      els.videoSubtitleOverlay.hidden = false;
    }
  }

  function updateActiveVideoSubtitle(curSec) {
    if (pState.videoSubMode !== "track" || !pState.videoCues.length) return;
    const match = pState.videoCues.find((c) => curSec >= c.start && curSec <= c.end);
    setSubtitleOverlayText(match ? match.text : "");
  }

  function stopLiveSubtitles() {
    if (pState.liveRecog) {
      const rec = pState.liveRecog;
      pState.liveRecog = null;
      try { rec.stop(); } catch {}
    }
    if (pState.videoSubMode === "live") {
      pState.videoSubMode = pState.videoCues.length ? "track" : "off";
      setSubtitleOverlayText("");
    }
    if (els.videoLiveCcBtn) {
      els.videoLiveCcBtn.className = "apple-blue-pill";
      els.videoLiveCcBtn.textContent = "🎙️ En vivo (tiempo real)";
    }
    if (els.videoCcBtn) els.videoCcBtn.classList.toggle("is-active", pState.videoSubMode !== "off");
  }

  function toggleLiveSubtitles() {
    if (pState.videoSubMode === "live") {
      stopLiveSubtitles();
      if (els.videoSubStatus) els.videoSubStatus.textContent = "Subtítulos en vivo desactivados";
      return;
    }
    const SR = window.SpeechRecognition || window.webkitSpeechRecognition;
    if (!SR) {
      if (els.videoSubStatus) {
        els.videoSubStatus.textContent = "Reconocimiento en vivo no disponible en este WebView; usa 'Generar pista' o carga un .srt/.vtt.";
      }
      return;
    }
    try {
      const recog = new SR();
      recog.continuous = true;
      recog.interimResults = true;
      recog.lang = els.videoSubLangSelect ? els.videoSubLangSelect.value : "es-MX";
      pState.videoSubMode = "live";
      pState.liveRecog = recog;

      recog.onresult = (event) => {
        let finalSeg = "";
        let interimSeg = "";
        for (let i = event.resultIndex; i < event.results.length; i++) {
          const transcript = event.results[i][0].transcript;
          if (event.results[i].isFinal) finalSeg += transcript + " ";
          else interimSeg += transcript;
        }
        const combined = (finalSeg + interimSeg).trim();
        if (combined) setSubtitleOverlayText(combined);
      };
      recog.onerror = (ev) => {
        if (ev.error === "not-allowed" || ev.error === "service-not-allowed") {
          stopLiveSubtitles();
          if (els.videoSubStatus) els.videoSubStatus.textContent = "Permiso de micrófono denegado para subtítulos en vivo.";
        }
      };
      recog.onend = () => {
        if (pState.videoSubMode === "live" && pState.liveRecog === recog) {
          try { recog.start(); } catch {}
        }
      };
      recog.start();
      if (els.videoLiveCcBtn) {
        els.videoLiveCcBtn.className = "apple-secondary-pill";
        els.videoLiveCcBtn.textContent = "⏹ Detener en vivo";
      }
      if (els.videoCcBtn) els.videoCcBtn.classList.add("is-active");
      if (els.videoSubStatus) els.videoSubStatus.textContent = "Subtítulos en vivo activos (escuchando audio)";
    } catch {
      stopLiveSubtitles();
      if (els.videoSubStatus) els.videoSubStatus.textContent = "No se pudo iniciar el reconocimiento en vivo.";
    }
  }

  async function loadVideoSubtitles(item) {
    pState.videoCues = [];
    if (pState.videoSubMode === "live") stopLiveSubtitles();
    pState.videoSubMode = "off";
    setSubtitleOverlayText("");
    if (els.videoCcBtn) els.videoCcBtn.classList.remove("is-active");
    if (!item || !item.path) return;
    try {
      const resp = await fetch(`/api/library/subtitles?path=${encodeURIComponent(item.path)}`);
      const data = await resp.json().catch(() => ({}));
      if (!pState.currentTrack || pState.currentTrack.path !== item.path) return;
      if (resp.ok && data.found && data.vtt) {
        pState.videoCues = parseVttOrSrtCues(data.vtt);
        if (pState.videoCues.length) {
          pState.videoSubMode = "track";
          if (els.videoCcBtn) els.videoCcBtn.classList.add("is-active");
          if (els.videoSubStatus) els.videoSubStatus.textContent = `Subtítulos cargados (${pState.videoCues.length} líneas)`;
          return;
        }
      }
      if (els.videoSubStatus) els.videoSubStatus.textContent = "Sin subtítulos integrados";
    } catch {
      if (!pState.currentTrack || pState.currentTrack.path !== item.path) return;
      if (els.videoSubStatus) els.videoSubStatus.textContent = "Sin subtítulos activos";
    }
  }

  function renderVideoUpNextDrawer() {
    if (!els.videoUpNextList || !els.videoUpNextCount) return;
    if (!pState.queue.length) {
      const allVideos = pState.library.filter((i) => i.kind === "video");
      if (allVideos.length) pState.queue = allVideos;
    }
    const q = pState.queue;
    els.videoUpNextCount.textContent = `${q.length} elemento${q.length === 1 ? "" : "s"}`;
    els.videoUpNextList.innerHTML = "";

    let dragSrc = null;
    q.forEach((item, idx) => {
      const row = document.createElement("div");
      row.className = "video-upnext-row";
      row.draggable = true;
      if (idx === pState.queueIndex || (pState.currentTrack && pState.currentTrack.path === item.path)) {
        row.classList.add("is-active");
      }

      row.addEventListener("dragstart", (e) => {
        dragSrc = idx;
        if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      });
      row.addEventListener("dragover", (e) => {
        e.preventDefault();
        if (dragSrc !== null && dragSrc !== idx) row.classList.add("is-drag-over");
      });
      row.addEventListener("dragleave", () => row.classList.remove("is-drag-over"));
      row.addEventListener("drop", (e) => {
        e.preventDefault();
        row.classList.remove("is-drag-over");
        if (dragSrc !== null && dragSrc !== idx) {
          moveQueueItem(dragSrc, idx);
          renderVideoUpNextDrawer();
        }
        dragSrc = null;
      });

      const thumb = createThumbElement(item, "video-upnext-thumb", "🎬");
      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "video-upnext-copy";
      copy.innerHTML = `<strong>${escapeHtml(item.title || item.filename)}</strong><span>${escapeHtml([item.ext, item.duration ? formatTime(item.duration) : ""].filter(Boolean).join(" · "))}</span>`;
      copy.addEventListener("click", () => playTrackItem(item, q, false, { context: pState.nowPlayingContext, openSheet: true }));

      const acts = document.createElement("div");
      acts.className = "library-row-actions";
      if (idx > 0) {
        const up = document.createElement("button");
        up.type = "button";
        up.className = "circle-action-outline";
        up.textContent = "↑";
        up.addEventListener("click", () => { moveQueueItem(idx, idx - 1); renderVideoUpNextDrawer(); });
        acts.appendChild(up);
      }
      if (idx < q.length - 1) {
        const down = document.createElement("button");
        down.type = "button";
        down.className = "circle-action-outline";
        down.textContent = "↓";
        down.addEventListener("click", () => { moveQueueItem(idx, idx + 1); renderVideoUpNextDrawer(); });
        acts.appendChild(down);
      }
      const rm = document.createElement("button");
      rm.type = "button";
      rm.className = "circle-action-outline";
      rm.textContent = "✕";
      rm.addEventListener("click", () => {
        pState.queue.splice(idx, 1);
        if (idx < pState.queueIndex) pState.queueIndex -= 1;
        renderVideoUpNextDrawer();
      });
      acts.appendChild(rm);

      row.append(thumb, copy, acts);
      els.videoUpNextList.appendChild(row);
    });
  }

  function closeTrackActionSheet() {
    if (!els.trackActionSheet) return;
    pState.actionSheetItem = null;
    els.trackActionSheet.hidden = true;
  }

  function openTrackActionSheet(item) {
    if (!item || !els.trackActionSheet) return;
    pState.actionSheetItem = item;
    els.tasTitle.textContent = item.title || item.filename;
    els.tasSub.textContent = [item.artist, item.album, item.ext, item.duration ? formatTime(item.duration) : ""].filter(Boolean).join(" · ");
    const covUrl = coverUrlFor(item);
    if (covUrl) {
      els.tasThumb.onerror = () => {
        els.tasThumb.hidden = true;
        els.tasFallback.textContent = item.kind === "video" ? "🎬" : "♪";
        els.tasFallback.hidden = false;
      };
      els.tasThumb.src = covUrl;
      els.tasThumb.hidden = false;
      els.tasFallback.hidden = true;
    } else {
      els.tasThumb.hidden = true;
      els.tasFallback.textContent = item.kind === "video" ? "🎬" : "♪";
      els.tasFallback.hidden = false;
    }

    const isFav = pState.favorites.has(item.path);
    const actions = [
      {
        icon: "⏭",
        label: "Reproducir a continuación",
        onClick: () => {
          addTrackAsPlayNext(item);
          closeTrackActionSheet();
        },
      },
      {
        icon: "➕",
        label: "Agregar al final de la cola",
        onClick: () => {
          if (!pState.queue.length) playTrackItem(item, [item]);
          else if (!pState.queue.some((q) => q.path === item.path)) pState.queue.push(item);
          closeTrackActionSheet();
        },
      },
      {
        icon: "📑",
        label: "Agregar a lista de reproducción",
        onClick: () => {
          closeTrackActionSheet();
          openAddToPlaylistModal(item);
        },
      },
      {
        icon: isFav ? "♥" : "♡",
        label: isFav ? "Quitar de Favoritas" : "Marcar como Favorita",
        onClick: () => {
          toggleFavorite(item.path);
          closeTrackActionSheet();
        },
      },
    ];

    if (item.kind === "audio") {
      actions.push({
        icon: "🏷️",
        label: "Editar metadatos y carátula",
        onClick: () => {
          closeTrackActionSheet();
          openMetadataModal(item);
        },
      });
      if (window.ExclaimUSB && typeof window.ExclaimUSB.openAudioConvertModal === "function") {
        actions.push({
          icon: "🔄",
          label: "Convertir formato (MP3 / M4A / FLAC...)",
          onClick: () => {
            closeTrackActionSheet();
            window.ExclaimUSB.openAudioConvertModal({
              scope: "library",
              paths: [item.path],
              label: item.title || item.filename,
            });
          },
        });
      }
    }
    if (item.album || item.folder_group) {
      const albKey = item.album || item.folder_group;
      actions.push({
        icon: "💿",
        label: `Ir al álbum: ${albKey}`,
        onClick: () => {
          closeTrackActionSheet();
          pState.selectedAlbumKey = albKey;
          switchSubtab("albums");
        },
      });
    }
    if (item.artist) {
      const firstArtist = splitMultiValues(item.artist)[0] || item.artist;
      actions.push({
        icon: "🎤",
        label: `Ir al artista: ${firstArtist}`,
        onClick: () => {
          closeTrackActionSheet();
          pState.selectedArtistKey = firstArtist;
          switchSubtab("artists");
        },
      });
    }
    actions.push({
      icon: "ⓘ",
      label: "Detalles del archivo",
      onClick: () => {
        closeTrackActionSheet();
        openTrackInfoModal(item);
      },
    });

    els.tasActionsList.innerHTML = "";
    actions.forEach((act) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "inset-row tas-action-row";
      btn.innerHTML = `<span class="tas-action-icon">${escapeHtml(act.icon)}</span><span class="inset-row-title">${escapeHtml(act.label)}</span>`;
      btn.addEventListener("click", act.onClick);
      els.tasActionsList.appendChild(btn);
    });
    els.trackActionSheet.hidden = false;
  }

  function openAddToPlaylistModal(item) {
    pState.addToPlTrackPath = item.path;
    els.addToPlTrackName.textContent = `${item.title || item.filename} (${item.kind === "video" ? "Video" : "Audio"})`;
    els.addToPlList.innerHTML = "";
    pState.playlists.forEach((pl) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "inset-row";
      const already = (pl.items || []).includes(item.path);
      if (already) btn.classList.add("is-selected");
      const main = document.createElement("div");
      main.className = "inset-row-main";
      main.innerHTML = `<span class="inset-row-title">${escapeHtml(pl.name)}</span><span class="inset-row-sub">${(pl.items || []).length} elementos${already ? " · Ya agregada" : ""}</span>`;
      btn.appendChild(main);
      btn.addEventListener("click", async () => {
        if (!already) await updatePlaylistRemote(pl.id, { items: [...(pl.items || []), item.path] });
        els.addToPlaylistModal.hidden = true;
      });
      els.addToPlList.appendChild(btn);
    });
    els.addToPlaylistModal.hidden = false;
  }

  // =========================================================================
  // Equalizer UI, Balance L/R & Presets
  // =========================================================================
  function formatBalanceLabel(val) {
    const num = Number(val || 0);
    if (Math.abs(num) < 0.04) return "Centro";
    const pct = Math.round(Math.abs(num) * 100);
    return num < 0 ? `${pct}% Izq.` : `${pct}% Der.`;
  }

  function renderEqUI() {
    els.eqEnabledSwitch.checked = Boolean(pState.prefs.eqEnabled);
    els.eqLimiterSwitch.checked = Boolean(pState.prefs.eqLimiter);
    els.eqPreampSlider.value = String(pState.prefs.eqPreamp || 0);
    els.eqPreampVal.textContent = `${Number(pState.prefs.eqPreamp || 0) > 0 ? "+" : ""}${Number(pState.prefs.eqPreamp || 0).toFixed(1)} dB`;
    els.eqBalanceSlider.value = String(pState.prefs.eqBalance || 0);
    els.eqBalanceVal.textContent = formatBalanceLabel(pState.prefs.eqBalance);

    els.eqPresetsRow.innerHTML = "";
    Object.entries(EQ_PRESETS).forEach(([key, preset]) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = pState.prefs.eqPreset === key ? "apple-blue-pill" : "apple-secondary-pill";
      btn.textContent = preset.name;
      btn.addEventListener("click", () => applyEqPreset(key));
      els.eqPresetsRow.appendChild(btn);
    });

    els.eqBandsGrid.innerHTML = "";
    EQ_FREQS.forEach((_, idx) => {
      const val = Number(pState.prefs.eqGains[idx] || 0);
      const col = document.createElement("div");
      col.className = "eq-band-col";
      const dbLabel = document.createElement("span");
      dbLabel.className = "eq-band-db";
      dbLabel.textContent = `${val > 0 ? "+" : ""}${val.toFixed(0)}`;
      const slider = document.createElement("input");
      slider.type = "range";
      slider.min = "-12";
      slider.max = "12";
      slider.step = "0.5";
      slider.value = String(val);
      slider.className = "eq-band-slider";
      slider.setAttribute("aria-label", `${EQ_LABELS[idx]} Hz`);
      slider.addEventListener("input", () => {
        ensureAudioGraph();
        const nextVal = Number(slider.value);
        pState.prefs.eqGains[idx] = nextVal;
        pState.prefs.eqPreset = "custom";
        dbLabel.textContent = `${nextVal > 0 ? "+" : ""}${nextVal.toFixed(0)}`;
        savePrefs();
        syncEqAudioNodes();
        highlightPresetChip("custom");
      });
      const freqLabel = document.createElement("span");
      freqLabel.className = "eq-band-freq";
      freqLabel.textContent = EQ_LABELS[idx];
      col.append(dbLabel, slider, freqLabel);
      els.eqBandsGrid.appendChild(col);
    });
  }

  function highlightPresetChip(activeKey) {
    const keys = Object.keys(EQ_PRESETS);
    Array.from(els.eqPresetsRow.children).forEach((btn, idx) => {
      btn.className = keys[idx] === activeKey ? "apple-blue-pill" : "apple-secondary-pill";
    });
  }

  function applyEqPreset(key) {
    const preset = EQ_PRESETS[key];
    if (!preset) return;
    ensureAudioGraph();
    pState.prefs.eqPreset = key;
    if (key !== "custom") {
      pState.prefs.eqPreamp = preset.preamp;
      pState.prefs.eqGains = preset.gains.slice();
    }
    pState.prefs.eqEnabled = true;
    savePrefs();
    syncEqAudioNodes();
    renderEqUI();
  }

  function applyQuickTweak(tweak) {
    if (tweak === "more_bass") applyEqPreset("bass_boost");
    else if (tweak === "more_treble") applyEqPreset("treble_clarity");
    else if (tweak === "clear_vocals") applyEqPreset("vocal");
    else if (tweak === "warm") {
      ensureAudioGraph();
      pState.prefs.eqPreset = "custom";
      pState.prefs.eqEnabled = true;
      pState.prefs.eqPreamp = -1.5;
      pState.prefs.eqGains = [3.5, 4, 3, 1.5, 0, 0, -0.5, -1, -1.5, -2];
      savePrefs();
      syncEqAudioNodes();
      renderEqUI();
    }
  }

  function applyPlayerCustomStyles() {
    const accent = pState.prefs.accentColor || "#ff2d55";
    document.documentElement.style.setProperty("--player-accent", accent);
    els.playerStageCard.setAttribute("data-stage-theme", pState.prefs.nowPlayingTheme || "glass");
    els.nowPlayingThemePills.querySelectorAll("[data-np-theme]").forEach((btn) => {
      btn.className = btn.getAttribute("data-np-theme") === (pState.prefs.nowPlayingTheme || "glass") ? "apple-blue-pill" : "apple-secondary-pill";
    });
    els.playerAccentSwatches.querySelectorAll(".accent-swatch").forEach((sw) => {
      sw.classList.toggle("is-active", sw.getAttribute("data-accent") === accent);
    });
    els.visualizerStylePills.querySelectorAll("[data-vis-style]").forEach((btn) => {
      btn.className = btn.getAttribute("data-vis-style") === pState.prefs.visualizerStyle ? "apple-blue-pill" : "apple-secondary-pill";
    });
    els.prefDynamicColor.checked = Boolean(pState.prefs.dynamicColor);
    const currentAppTheme = (typeof window.__getAppTheme === "function" ? window.__getAppTheme() : document.documentElement.getAttribute("data-theme")) || "dark";
    els.prefAmoledMode.checked = currentAppTheme === "amoled";
    els.prefFadeSwitch.checked = Boolean(pState.prefs.fadeEnabled);
    els.prefFadeMsSelect.value = String(pState.prefs.fadeDurationMs || 450);
    els.prefAmbientBg.checked = Boolean(pState.prefs.ambientBg);
    els.prefAutoAdvance.checked = Boolean(pState.prefs.autoAdvance);
    els.prefMiniPlayer.checked = Boolean(pState.prefs.miniPlayerEnabled);
    if (pState.currentTrack) {
      els.playerAmbientBg.hidden = !(pState.prefs.ambientBg && pState.currentTrack.has_cover);
      if (pState.prefs.dynamicColor && !els.playerArtwork.hidden && els.playerArtwork.complete) {
        extractAndApplyDynamicColor(els.playerArtwork);
      }
    }
    renderLyricsPane();
    syncMiniPlayerVisibility();
  }

  // =========================================================================
  // Metadata Tagger Modal (Single + Batch Album/Folder)
  // =========================================================================
  function setMetaStatus(msg, isError = false) {
    if (!msg) {
      els.metaStatusMsg.hidden = true;
      return;
    }
    els.metaStatusMsg.textContent = msg;
    els.metaStatusMsg.className = `meta-status-msg ${isError ? "is-error" : "is-ok"}`;
    els.metaStatusMsg.hidden = false;
  }

  function setCoverPreviewSrc(src) {
    if (src) {
      els.metaCoverPreview.src = src;
      els.metaCoverPreview.hidden = false;
      els.metaCoverEmpty.hidden = true;
    } else {
      els.metaCoverPreview.hidden = true;
      els.metaCoverEmpty.hidden = false;
    }
  }

  function openMetadataModal(item, externalCfg = null) {
    pState.metaExternalConfig = externalCfg || null;
    pState.metaBatchItems = null;
    pState.metaTargetItem = item;
    pState.metaCoverBase64 = null;
    els.metaPickOtherFileBtn.hidden = Boolean(externalCfg);
    els.metaModalTitle.textContent = "Editor de metadatos y carátula";
    els.metaTargetFileName.textContent = item.filename || item.path;
    els.metaTitle.disabled = false;
    els.metaTrack.disabled = false;
    els.metaTitle.value = item.title || "";
    els.metaArtist.value = item.artist || "";
    els.metaAlbum.value = item.album || "";
    els.metaYear.value = item.year || "";
    els.metaTrack.value = item.track || "";
    els.metaGenre.value = item.genre || "";
    els.metaCoverUrl.value = "";
    els.metaAutoQuery.value = [item.artist, item.title || item.filename].filter(Boolean).join(" ").trim();
    els.metaAutoResults.innerHTML = "";
    els.metaAutoResults.hidden = true;
    const wavHint = (item.ext || "").toUpperCase() === "WAV"
      ? "Los metadatos y carátula se incrustan dentro del archivo WAV (ID3v2 + RIFF). Nota: el Explorador de Windows no muestra etiquetas ni portadas en archivos WAV (sí en reproductores externos o en FLAC/MP3/M4A)."
      : "";
    setMetaStatus(wavHint, false);
    const previewUrl = externalCfg && typeof externalCfg.getCoverUrl === "function"
      ? externalCfg.getCoverUrl(item)
      : coverUrlFor(item, true);
    setCoverPreviewSrc(previewUrl);
    els.metadataModal.hidden = false;
  }

  function openBatchMetadataModal(items, label, externalCfg = null) {
    if (!items || !items.length) return;
    pState.metaExternalConfig = externalCfg || null;
    pState.metaBatchItems = items.slice();
    pState.metaTargetItem = items[0];
    pState.metaCoverBase64 = null;
    els.metaPickOtherFileBtn.hidden = Boolean(externalCfg);
    els.metaModalTitle.textContent = `Etiquetar álbum / lote (${items.length} pistas)`;
    els.metaTargetFileName.textContent = `${label} — se aplicará Artista, Álbum, Año, Género y Carátula a todas las pistas`;
    els.metaTitle.value = "";
    els.metaTitle.disabled = true;
    els.metaTrack.value = "";
    els.metaTrack.disabled = true;
    els.metaArtist.value = items[0].artist || "";
    els.metaAlbum.value = items[0].album || label || "";
    els.metaYear.value = items[0].year || "";
    els.metaGenre.value = items[0].genre || "";
    els.metaCoverUrl.value = "";
    els.metaAutoQuery.value = `${items[0].artist || ""} ${label || ""}`.trim();
    els.metaAutoResults.innerHTML = "";
    els.metaAutoResults.hidden = true;
    const hasWav = items.some((i) => (i.ext || "").toUpperCase() === "WAV");
    setMetaStatus(
      hasWav
        ? "Los metadatos y carátula se incrustan dentro de los archivos (en WAV mediante ID3v2 + RIFF). El Explorador de Windows oculta carátulas WAV, pero sí las leen reproductores externos o formatos FLAC/MP3/M4A."
        : "",
      false,
    );
    const sampleItem = items.find((i) => i.has_cover) || items[0];
    const previewUrl = externalCfg && typeof externalCfg.getCoverUrl === "function"
      ? externalCfg.getCoverUrl(sampleItem)
      : coverUrlFor(sampleItem, true);
    setCoverPreviewSrc(previewUrl);
    els.metadataModal.hidden = false;
  }

  async function searchMetadataAuto() {
    const q = els.metaAutoQuery.value.trim();
    if (!q) {
      setMetaStatus("Escribe un título o artista para buscar.", true);
      return;
    }
    setMetaStatus("");
    els.metaAutoSearchBtn.disabled = true;
    els.metaAutoSearchBtn.textContent = "Buscando...";
    try {
      const resp = await fetch("/api/library/metadata/auto", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ query: q, limit: 6 }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudo completar la búsqueda.");
      const results = Array.isArray(data.results) ? data.results : [];
      els.metaAutoResults.innerHTML = "";
      if (!results.length) {
        els.metaAutoResults.hidden = true;
        setMetaStatus("Sin coincidencias automáticas. Ajusta la búsqueda o edita manualmente.", true);
        return;
      }
      results.forEach((cand) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "meta-cand-row";
        const img = document.createElement("img");
        img.src = cand.cover_url ? `/api/thumbnail?url=${encodeURIComponent(cand.cover_url)}` : "/static/icon.png";
        img.alt = "";
        const copy = document.createElement("div");
        copy.className = "meta-cand-copy";
        copy.innerHTML = `<strong>${escapeHtml(cand.title)}</strong><span>${escapeHtml([cand.artist, cand.album, cand.year].filter(Boolean).join(" · "))}</span>`;
        btn.append(img, copy);
        btn.addEventListener("click", () => {
          if (!pState.metaBatchItems) els.metaTitle.value = cand.title || "";
          els.metaArtist.value = cand.artist || "";
          els.metaAlbum.value = cand.album || "";
          els.metaYear.value = cand.year || "";
          els.metaGenre.value = cand.genre || "";
          if (!pState.metaBatchItems) els.metaTrack.value = cand.track || "";
          els.metaCoverUrl.value = cand.cover_url || "";
          pState.metaCoverBase64 = null;
          if (cand.cover_url) setCoverPreviewSrc(`/api/thumbnail?url=${encodeURIComponent(cand.cover_url)}`);
          setMetaStatus("Campos rellenados automáticamente. Pulsa \"Aplicar metadatos al archivo\".", false);
        });
        els.metaAutoResults.appendChild(btn);
      });
      els.metaAutoResults.hidden = false;
    } catch (err) {
      setMetaStatus(err instanceof Error ? err.message : "Error de red al buscar metadatos.", true);
    } finally {
      els.metaAutoSearchBtn.disabled = false;
      els.metaAutoSearchBtn.textContent = "Buscar auto";
    }
  }

  async function applyMetadataChanges() {
    const extCfg = pState.metaExternalConfig;
    const endpoint = extCfg && extCfg.endpoint ? extCfg.endpoint : "/api/library/metadata/apply";
    const extraPayload = extCfg && extCfg.extraPayload ? extCfg.extraPayload : {};

    const batch = pState.metaBatchItems;
    if (batch && batch.length > 0) {
      els.metaApplyBtn.disabled = true;
      setMetaStatus("");
      if (extCfg && typeof extCfg.prepareSave === "function") {
        await extCfg.prepareSave(batch[0]);
      }
      let done = 0;
      const total = batch.length;
      for (const item of batch) {
        els.metaApplyBtn.textContent = `Aplicando ${done + 1}/${total}...`;
        try {
          const resp = await fetch(endpoint, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              ...extraPayload,
              path: item.path,
              artist: els.metaArtist.value || null,
              album: els.metaAlbum.value || null,
              year: els.metaYear.value || null,
              genre: els.metaGenre.value || null,
              cover_url: els.metaCoverUrl.value.trim() || null,
              cover_base64: pState.metaCoverBase64,
            }),
          });
          if (resp.ok) {
            const d = await resp.json().catch(() => ({}));
            if (d.item && !extCfg) pState.coverBustMap.set(d.item.path, Date.now());
            done++;
          }
        } catch {}
      }
      if (extCfg && typeof extCfg.onApplied === "function") {
        await extCfg.onApplied(null);
      } else {
        await refreshLibrary();
      }
      els.metaApplyBtn.disabled = false;
      els.metaApplyBtn.textContent = "Aplicar metadatos al archivo";
      setMetaStatus(`✓ Etiquetas aplicadas a ${done} de ${total} pistas.`, done === 0);
      return;
    }

    if (!pState.metaTargetItem) return;
    els.metaApplyBtn.disabled = true;
    els.metaApplyBtn.textContent = "Guardando etiquetas...";
    setMetaStatus("");
    try {
      if (extCfg && typeof extCfg.prepareSave === "function") {
        await extCfg.prepareSave(pState.metaTargetItem);
      }
      const hasCoverInput = Boolean(els.metaCoverUrl.value.trim() || pState.metaCoverBase64);
      const resp = await fetch(endpoint, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          ...extraPayload,
          path: pState.metaTargetItem.path,
          title: els.metaTitle.value,
          artist: els.metaArtist.value,
          album: els.metaAlbum.value,
          year: els.metaYear.value,
          genre: els.metaGenre.value,
          track: els.metaTrack.value,
          cover_url: els.metaCoverUrl.value.trim() || null,
          cover_base64: pState.metaCoverBase64,
        }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.detail || "No se pudieron aplicar los metadatos.");
      const updated = data.item;
      const oldPath = pState.metaTargetItem.path;
      if (updated) {
        if (hasCoverInput || updated.has_cover) {
          updated.has_cover = true;
          if (!extCfg) pState.coverBustMap.set(updated.path, Date.now());
        }
        pState.metaTargetItem = updated;
        if (!extCfg && pState.currentTrack && (pState.currentTrack.path === oldPath || pState.currentTrack.path === updated.path)) {
          pState.currentTrack = updated;
          updateNowPlayingUI(updated, true);
          updateMediaSession(updated);
          syncNativeLockScreen(!activeMediaElement().paused);
        }
        const previewUrl = extCfg && typeof extCfg.getCoverUrl === "function"
          ? extCfg.getCoverUrl(updated, true)
          : coverUrlFor(updated, true);
        setCoverPreviewSrc(previewUrl);
      }
      if (extCfg && typeof extCfg.onApplied === "function") {
        await extCfg.onApplied(updated || null);
      } else {
        await refreshLibrary();
      }
      const isWav = (updated?.ext || "").toUpperCase() === "WAV" || String(oldPath || "").toLowerCase().endsWith(".wav");
      setMetaStatus(
        isWav
          ? "✓ Metadatos y carátula incrustados dentro del archivo WAV (ID3v2 + RIFF). El Explorador de Windows no muestra carátulas WAV, pero sí reproductores como VLC o formatos FLAC/MP3/M4A."
          : "✓ Metadatos y carátula incrustados directamente en el archivo.",
        false,
      );
    } catch (err) {
      setMetaStatus(err instanceof Error ? err.message : "Error al guardar metadatos.", true);
    } finally {
      els.metaApplyBtn.disabled = false;
      els.metaApplyBtn.textContent = "Aplicar metadatos al archivo";
    }
  }

  function escapeHtml(str) {
    return String(str || "").replace(/[&<>"']/g, (ch) => ({
      "&": "&amp;",
      "<": "&lt;",
      ">": "&gt;",
      '"': "&quot;",
      "'": "&#39;",
    }[ch]));
  }

  function switchSubtab(tab) {
    pState.activeSubtab = tab;
    document.querySelectorAll("[data-player-panel]").forEach((panel) => {
      panel.hidden = panel.getAttribute("data-player-panel") !== tab;
    });
    renderActiveLibraryView();
    if (els.playerNavStrip) {
      const activeBtn = els.playerNavStrip.querySelector(`[data-player-tab="${tab}"]`);
      if (activeBtn && typeof activeBtn.scrollIntoView === "function") {
        activeBtn.scrollIntoView({ behavior: "smooth", block: "nearest", inline: "center" });
      }
    }
  }

  function setSearchDrawer(open) {
    pState.searchDrawerOpen = Boolean(open);
    if (els.playerCollapsibleSearch) els.playerCollapsibleSearch.hidden = !pState.searchDrawerOpen;
    if (els.playerSearchToggleBtn) {
      els.playerSearchToggleBtn.classList.toggle("is-active", pState.searchDrawerOpen);
      els.playerSearchToggleBtn.setAttribute("aria-expanded", String(pState.searchDrawerOpen));
    }
    if (pState.searchDrawerOpen) {
      setImportDrawer(false);
      els.librarySearchInput.focus();
    }
  }

  function setImportDrawer(open) {
    pState.importDrawerOpen = Boolean(open);
    if (els.playerCollapsibleImport) els.playerCollapsibleImport.hidden = !pState.importDrawerOpen;
    if (els.playerImportToggleBtn) {
      els.playerImportToggleBtn.classList.toggle("is-active", pState.importDrawerOpen);
      els.playerImportToggleBtn.setAttribute("aria-expanded", String(pState.importDrawerOpen));
    }
    if (pState.importDrawerOpen) {
      setSearchDrawer(false);
    }
  }

  // =========================================================================
  // Event Listeners
  // =========================================================================
  bindMediaEvents(els.nativeAudioEl);
  bindMediaEvents(els.nativeVideoEl);

  els.playerPlayBtn.addEventListener("click", () => togglePlayPause("toggle"));
  els.miniPlayerPlayBtn.addEventListener("click", () => togglePlayPause("toggle"));
  els.playerPrevBtn.addEventListener("click", playPrev);
  els.playerNextBtn.addEventListener("click", () => playNext(false));
  els.miniPlayerNextBtn.addEventListener("click", () => playNext(false));
  els.playerBack10Btn.addEventListener("click", () => seekDelta(-10));
  els.playerFwd10Btn.addEventListener("click", () => seekDelta(10));

  els.playerShuffleBtn.addEventListener("click", () => {
    pState.shuffle = !pState.shuffle;
    els.playerShuffleBtn.classList.toggle("is-active", pState.shuffle);
  });

  els.playerRepeatBtn.addEventListener("click", () => {
    const order = ["off", "all", "one"];
    pState.repeat = order[(order.indexOf(pState.repeat) + 1) % order.length];
    els.playerRepeatBtn.classList.toggle("is-active", pState.repeat !== "off");
    els.playerRepeatBtn.title = pState.repeat === "one" ? "Repetir pista (1)" : pState.repeat === "all" ? "Repetir lista" : "No repetir";
  });

  els.playerSeek.addEventListener("input", () => {
    pState.seeking = true;
    els.playerCurrentTime.textContent = formatTime(Number(els.playerSeek.value));
  });
  els.playerSeek.addEventListener("change", () => {
    if (pState.currentTrack) activeMediaElement().currentTime = Number(els.playerSeek.value);
    pState.seeking = false;
  });

  els.playerVolume.value = String(pState.prefs.volume ?? 1);
  els.playerVolume.addEventListener("input", () => {
    const val = Number(els.playerVolume.value);
    pState.prefs.volume = val;
    pState.muted = val === 0;
    savePrefs();
    els.nativeAudioEl.volume = val;
    els.nativeVideoEl.volume = val;
    syncVideoVolMeters();
  });
  els.playerMuteBtn.addEventListener("click", () => {
    pState.muted = !pState.muted;
    const v = pState.muted ? 0 : Number(pState.prefs.volume || 1);
    els.nativeAudioEl.volume = v;
    els.nativeVideoEl.volume = v;
    els.playerMuteBtn.classList.toggle("is-active", pState.muted);
    syncVideoVolMeters();
  });

  els.playerFavBtn.addEventListener("click", () => {
    if (pState.currentTrack) toggleFavorite(pState.currentTrack.path);
  });
  els.playerLyricsBtn.addEventListener("click", () => {
    pState.lyricsOpen = !pState.lyricsOpen;
    renderLyricsPane();
  });
  els.lyricsAutoBtn.addEventListener("click", () => openLyricsModal(true));
  els.lyricsEditBtn.addEventListener("click", () => openLyricsModal(false));
  els.closeLyricsModalBtn.addEventListener("click", () => { els.lyricsModal.hidden = true; });
  els.lyricsSearchBtn.addEventListener("click", searchLyricsOnline);
  els.saveLyricsBtn.addEventListener("click", saveEditedLyrics);
  els.lyricsLoadLrcInput.addEventListener("change", async () => {
    const file = els.lyricsLoadLrcInput.files && els.lyricsLoadLrcInput.files[0];
    if (!file) return;
    els.lyricsEditorInput.value = await file.text();
  });

  els.playerTrackInfoBtn.addEventListener("click", openTrackInfoModal);
  els.closeTrackInfoBtn.addEventListener("click", () => { els.trackInfoModal.hidden = true; });
  if (els.trackInfoModal) {
    els.trackInfoModal.addEventListener("click", (e) => {
      if (e.target === els.trackInfoModal) els.trackInfoModal.hidden = true;
    });
  }

  els.playerSpeedBtn.textContent = `${pState.prefs.speed || 1}x`;
  els.playerSpeedBtn.addEventListener("click", cycleSpeed);
  els.playerSleepBtn.addEventListener("click", cycleSleepTimer);
  els.playerAbBtn.addEventListener("click", handleAbButton);
  els.playerQueueBtn.addEventListener("click", openQueueModal);
  els.closeQueueModalBtn.addEventListener("click", () => { els.queueModal.hidden = true; });
  if (els.queueModal) {
    els.queueModal.addEventListener("click", (e) => {
      if (e.target === els.queueModal) els.queueModal.hidden = true;
    });
  }
  els.clearQueueBtn.addEventListener("click", () => {
    pState.queue = pState.currentTrack ? [pState.currentTrack] : [];
    pState.queueIndex = pState.currentTrack ? 0 : -1;
    openQueueModal();
    renderVideoUpNextDrawer();
  });
  els.saveQueueAsPlaylistBtn.addEventListener("click", async () => {
    if (!pState.queue.length) return;
    const name = window.prompt("Nombre de la nueva lista desde la cola:", "Mi cola actual");
    if (!name || !name.trim()) return;
    const resp = await fetch("/api/library/playlists", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: name.trim(), kind: "mixed", items: pState.queue.map((i) => i.path) }),
    });
    if (resp.ok) {
      els.queueModal.hidden = true;
      await refreshLibrary();
    }
  });

  els.playerTagCurrentBtn.addEventListener("click", () => {
    if (pState.currentTrack && pState.currentTrack.kind === "audio") openMetadataModal(pState.currentTrack);
  });

  // =========================================================================
  // Samsung-Style Cinema Video Controls, Gestures, Fullscreen & Subtitles
  // =========================================================================
  if (els.videoFitBtn) {
    els.videoFitBtn.addEventListener("click", () => {
      cycleVideoFit();
      showVideoHud(true);
    });
  }
  if (els.videoHudSpeedBtn) {
    els.videoHudSpeedBtn.addEventListener("click", () => {
      cycleSpeed();
      showVideoHud(true);
    });
  }
  if (els.videoLockBtn) {
    els.videoLockBtn.addEventListener("click", () => setVideoLocked(!pState.videoLocked));
  }
  if (els.videoUnlockBtn) {
    els.videoUnlockBtn.addEventListener("click", () => setVideoLocked(false));
  }
  if (els.videoUpNextToggleBtn) {
    els.videoUpNextToggleBtn.addEventListener("click", () => {
      if (!els.videoUpNextDrawer) return;
      const open = els.videoUpNextDrawer.hidden;
      els.videoUpNextDrawer.hidden = !open;
      if (els.videoSubPopover) els.videoSubPopover.hidden = true;
      if (open) renderVideoUpNextDrawer();
      showVideoHud(!open);
    });
  }
  if (els.closeVideoUpNextBtn) {
    els.closeVideoUpNextBtn.addEventListener("click", () => {
      if (els.videoUpNextDrawer) els.videoUpNextDrawer.hidden = true;
      showVideoHud(true);
    });
  }
  if (els.videoCcBtn) {
    els.videoCcBtn.addEventListener("click", () => {
      if (!els.videoSubPopover) return;
      const open = els.videoSubPopover.hidden;
      els.videoSubPopover.hidden = !open;
      if (els.videoUpNextDrawer) els.videoUpNextDrawer.hidden = true;
      showVideoHud(!open);
    });
  }
  if (els.closeVideoSubPopBtn) {
    els.closeVideoSubPopBtn.addEventListener("click", () => {
      if (els.videoSubPopover) els.videoSubPopover.hidden = true;
      showVideoHud(true);
    });
  }
  if (els.videoLiveCcBtn) {
    els.videoLiveCcBtn.addEventListener("click", toggleLiveSubtitles);
  }
  if (els.videoOffSubBtn) {
    els.videoOffSubBtn.addEventListener("click", () => {
      stopLiveSubtitles();
      pState.videoSubMode = "off";
      setSubtitleOverlayText("");
      if (els.videoCcBtn) els.videoCcBtn.classList.remove("is-active");
      if (els.videoSubStatus) els.videoSubStatus.textContent = "Subtítulos desactivados";
    });
  }
  if (els.videoLoadSubInput) {
    els.videoLoadSubInput.addEventListener("change", async () => {
      const f = els.videoLoadSubInput.files && els.videoLoadSubInput.files[0];
      if (!f) return;
      const raw = await f.text();
      pState.videoCues = parseVttOrSrtCues(raw);
      if (pState.videoSubMode === "live") stopLiveSubtitles();
      pState.videoSubMode = pState.videoCues.length ? "track" : "off";
      if (els.videoCcBtn) els.videoCcBtn.classList.toggle("is-active", pState.videoCues.length > 0);
      if (els.videoSubStatus) {
        els.videoSubStatus.textContent = pState.videoCues.length
          ? `${f.name} (${pState.videoCues.length} líneas)`
          : "No se encontraron marcas de tiempo válidas";
      }
      updateActiveVideoSubtitle(els.nativeVideoEl.currentTime || 0);
    });
  }
  if (els.videoGenAiSubBtn) {
    els.videoGenAiSubBtn.addEventListener("click", async () => {
      if (!pState.currentTrack || pState.currentTrack.kind !== "video") return;
      els.videoGenAiSubBtn.disabled = true;
      els.videoGenAiSubBtn.textContent = "Transcribiendo...";
      if (els.videoSubStatus) els.videoSubStatus.textContent = "Generando subtítulos del archivo...";
      try {
        const lang = els.videoSubLangSelect ? els.videoSubLangSelect.value : "es";
        const resp = await fetch("/api/library/subtitles/generate", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ path: pState.currentTrack.path, language: lang }),
        });
        const data = await resp.json().catch(() => ({}));
        if (!resp.ok) throw new Error(data.detail || "No se pudieron generar subtítulos.");
        pState.videoCues = parseVttOrSrtCues(data.vtt || "");
        if (pState.videoSubMode === "live") stopLiveSubtitles();
        pState.videoSubMode = pState.videoCues.length ? "track" : "off";
        if (els.videoCcBtn) els.videoCcBtn.classList.toggle("is-active", pState.videoCues.length > 0);
        if (els.videoSubStatus) els.videoSubStatus.textContent = `Subtítulos generados (${pState.videoCues.length} líneas)`;
        updateActiveVideoSubtitle(els.nativeVideoEl.currentTime || 0);
      } catch (err) {
        if (els.videoSubStatus) els.videoSubStatus.textContent = err instanceof Error ? err.message : "Error al generar subtítulos.";
      } finally {
        els.videoGenAiSubBtn.disabled = false;
        els.videoGenAiSubBtn.textContent = "✨ Generar pista del archivo";
      }
    });
  }
  if (els.videoSubSizePills) {
    els.videoSubSizePills.querySelectorAll("[data-sub-size]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const sz = btn.getAttribute("data-sub-size") || "md";
        pState.videoSubSize = sz;
        if (els.videoSubtitleOverlay) {
          els.videoSubtitleOverlay.classList.remove("sub-sm", "sub-md", "sub-lg");
          els.videoSubtitleOverlay.classList.add(`sub-${sz}`);
        }
        els.videoSubSizePills.querySelectorAll("[data-sub-size]").forEach((b) => {
          b.className = b === btn ? "apple-blue-pill" : "apple-secondary-pill";
        });
      });
    });
  }

  if (els.videoHudSeek) {
    els.videoHudSeek.addEventListener("input", () => {
      pState.seeking = true;
      if (els.videoHudCurTime) els.videoHudCurTime.textContent = formatTime(Number(els.videoHudSeek.value));
      showVideoHud(false);
    });
    els.videoHudSeek.addEventListener("change", () => {
      if (pState.currentTrack) els.nativeVideoEl.currentTime = Number(els.videoHudSeek.value);
      pState.seeking = false;
      showVideoHud(true);
    });
  }
  if (els.videoHudPlayBtn) els.videoHudPlayBtn.addEventListener("click", () => { togglePlayPause("toggle"); showVideoHud(true); });
  if (els.videoHudPrevBtn) els.videoHudPrevBtn.addEventListener("click", () => { playPrev(); showVideoHud(true); });
  if (els.videoHudNextBtn) els.videoHudNextBtn.addEventListener("click", () => { playNext(false); showVideoHud(true); });
  if (els.videoHudBack10Btn) els.videoHudBack10Btn.addEventListener("click", () => { seekDelta(-10); showVideoHud(true); });
  if (els.videoHudFwd10Btn) els.videoHudFwd10Btn.addEventListener("click", () => { seekDelta(10); showVideoHud(true); });

  if (els.pipBtn) {
    els.pipBtn.addEventListener("click", async () => {
      try {
        if (document.pictureInPictureElement) await document.exitPictureInPicture();
        else if (els.nativeVideoEl.requestPictureInPicture) await els.nativeVideoEl.requestPictureInPicture();
      } catch {}
    });
  }
  if (els.videoFullscreenBtn) {
    els.videoFullscreenBtn.addEventListener("click", () => {
      if (document.fullscreenElement) {
        document.exitFullscreen().catch(() => {});
      } else if (els.videoStage && els.videoStage.requestFullscreen) {
        els.videoStage.requestFullscreen().catch(() => {
          if (els.nativeVideoEl.webkitEnterFullscreen) els.nativeVideoEl.webkitEnterFullscreen();
        });
      } else if (els.nativeVideoEl.webkitEnterFullscreen) {
        els.nativeVideoEl.webkitEnterFullscreen();
      }
      showVideoHud(true);
    });
  }
  document.addEventListener("fullscreenchange", () => {
    if (els.videoStage) {
      els.videoStage.classList.toggle("is-fullscreen", document.fullscreenElement === els.videoStage);
    }
    showVideoHud(true);
  });

  if (els.videoGestureLayer) {
    let vgStart = null;
    let vgAxis = null; // 'bright' | 'vol' | 'seek'
    let vgLastTapTime = 0;
    let vgSingleTapTimer = null;
    let vgSeekTarget = 0;

    els.videoGestureLayer.addEventListener("pointerdown", (e) => {
      if (e.button && e.button !== 0) return;
      if (pState.videoLocked) return;
      const rect = els.videoGestureLayer.getBoundingClientRect();
      vgStart = {
        id: e.pointerId,
        x: e.clientX,
        y: e.clientY,
        relX: (e.clientX - rect.left) / Math.max(1, rect.width),
        rectW: Math.max(1, rect.width),
        rectH: Math.max(1, rect.height),
        startBright: pState.videoBrightness,
        startVol: pState.muted ? 0 : Number(els.nativeVideoEl.volume ?? pState.prefs.volume ?? 1),
        startTime: els.nativeVideoEl.currentTime || 0,
        dur: Number.isFinite(els.nativeVideoEl.duration) ? els.nativeVideoEl.duration : 0,
      };
      vgAxis = null;
      vgSeekTarget = vgStart.startTime;
      try { els.videoGestureLayer.setPointerCapture(e.pointerId); } catch {}
    });

    els.videoGestureLayer.addEventListener("pointermove", (e) => {
      if (!vgStart || e.pointerId !== vgStart.id || pState.videoLocked) return;
      const dx = e.clientX - vgStart.x;
      const dy = e.clientY - vgStart.y;
      if (!vgAxis) {
        if (Math.abs(dx) < 14 && Math.abs(dy) < 14) return;
        if (Math.abs(dx) > Math.abs(dy)) {
          vgAxis = "seek";
        } else if (vgStart.relX < 0.45) {
          vgAxis = "bright";
        } else {
          vgAxis = "vol";
        }
      }
      if (vgAxis === "bright") {
        const delta = -dy / Math.max(140, vgStart.rectH * 0.65);
        applyVideoBrightness(vgStart.startBright + delta);
        showVideoBrightHud();
      } else if (vgAxis === "vol") {
        const delta = -dy / Math.max(140, vgStart.rectH * 0.65);
        const nextVol = Math.max(0, Math.min(1, vgStart.startVol + delta));
        pState.prefs.volume = nextVol;
        pState.muted = nextVol === 0;
        els.nativeVideoEl.volume = nextVol;
        els.nativeAudioEl.volume = nextVol;
        els.playerVolume.value = String(nextVol);
        showVideoVolHud();
      } else if (vgAxis === "seek") {
        const deltaSec = (dx / vgStart.rectW) * Math.min(180, Math.max(45, vgStart.dur * 0.4 || 90));
        vgSeekTarget = Math.max(0, Math.min(vgStart.dur || 99999, vgStart.startTime + deltaSec));
        const sign = deltaSec >= 0 ? "+" : "-";
        if (els.videoSeekHud) {
          els.videoSeekHud.textContent = `${formatTime(vgSeekTarget)} (${sign}${Math.round(Math.abs(deltaSec))}s)`;
          els.videoSeekHud.hidden = false;
        }
      }
    });

    const endGesture = (e) => {
      if (!vgStart || e.pointerId !== vgStart.id) return;
      if (vgAxis === "seek") {
        els.nativeVideoEl.currentTime = vgSeekTarget;
        if (els.videoSeekHud) els.videoSeekHud.hidden = true;
      } else if (vgAxis === "vol") {
        savePrefs();
      } else if (!vgAxis) {
        const now = Date.now();
        const isLeft = vgStart.relX < 0.36;
        const isRight = vgStart.relX > 0.64;
        if (now - vgLastTapTime < 280 && (isLeft || isRight)) {
          clearTimeout(vgSingleTapTimer);
          vgLastTapTime = 0;
          seekDelta(isLeft ? -10 : 10);
          const badge = isLeft ? els.videoDblLeft : els.videoDblRight;
          if (badge) {
            badge.hidden = false;
            setTimeout(() => { badge.hidden = true; }, 650);
          }
        } else {
          vgLastTapTime = now;
          const hadPopup = !els.videoSubPopover.hidden || !els.videoUpNextDrawer.hidden;
          vgSingleTapTimer = setTimeout(() => {
            if (pState.videoLocked) {
              if (els.videoUnlockBtn) els.videoUnlockBtn.hidden = false;
              return;
            }
            if (hadPopup) {
              els.videoSubPopover.hidden = true;
              els.videoUpNextDrawer.hidden = true;
              showVideoHud(true);
            } else if (els.videoStage.classList.contains("is-hud-hidden")) {
              showVideoHud(true);
            } else {
              els.videoStage.classList.add("is-hud-hidden");
            }
          }, 220);
        }
      }
      vgStart = null;
      vgAxis = null;
    };

    els.videoGestureLayer.addEventListener("pointerup", endGesture);
    els.videoGestureLayer.addEventListener("pointercancel", endGesture);
    els.videoGestureLayer.addEventListener("wheel", (e) => {
      if (pState.videoLocked) return;
      e.preventDefault();
      const step = e.deltaY < 0 ? 0.05 : -0.05;
      if (e.shiftKey) {
        applyVideoBrightness(pState.videoBrightness + step);
        showVideoBrightHud();
      } else {
        const cur = pState.muted ? 0 : Number(els.nativeVideoEl.volume ?? pState.prefs.volume ?? 1);
        const nextVol = Math.max(0, Math.min(1, cur + step));
        pState.prefs.volume = nextVol;
        pState.muted = nextVol === 0;
        els.nativeVideoEl.volume = nextVol;
        els.nativeAudioEl.volume = nextVol;
        els.playerVolume.value = String(nextVol);
        savePrefs();
        showVideoVolHud();
      }
    }, { passive: false });
  }

  // Mini-player & Now Playing Sheet controls + functional drag-down handle
  els.miniPlayerOpenBtn.addEventListener("click", openNowPlayingSheet);
  if (els.miniPlayerExpandBtn) {
    els.miniPlayerExpandBtn.addEventListener("click", openNowPlayingSheet);
  }
  if (els.npCloseBtn) {
    els.npCloseBtn.addEventListener("click", closeNowPlayingSheet);
  }
  if (els.npSheetBackdrop) {
    els.npSheetBackdrop.addEventListener("click", closeNowPlayingSheet);
  }
  if (els.playerStageCard) {
    let activeDrag = null;
    const resetSheetVisual = () => {
      activeDrag = null;
      els.playerStageCard.style.transition = "";
      els.playerStageCard.style.transform = "";
      els.playerStageCard.style.borderRadius = "";
    };
    const commitOrSnapDrag = (dy, elapsed) => {
      if (dy > 80 || (dy > 35 && elapsed < 240)) {
        els.playerStageCard.style.transition = "transform 0.2s ease, opacity 0.2s ease";
        els.playerStageCard.style.transform = "translateY(100%)";
        setTimeout(() => {
          resetSheetVisual();
          closeNowPlayingSheet();
        }, 180);
      } else {
        resetSheetVisual();
      }
    };

    if (els.npDragZone) {
      els.npDragZone.addEventListener("pointerdown", (e) => {
        if (!pState.nowPlayingOpen) return;
        e.preventDefault();
        activeDrag = { id: e.pointerId, startY: e.clientY, startTime: Date.now(), dy: 0 };
        els.playerStageCard.style.transition = "none";
        try { els.npDragZone.setPointerCapture(e.pointerId); } catch {}
      });
      els.npDragZone.addEventListener("pointermove", (e) => {
        if (!activeDrag || e.pointerId !== activeDrag.id) return;
        const dy = Math.max(0, e.clientY - activeDrag.startY);
        activeDrag.dy = dy;
        els.playerStageCard.style.transform = `translateY(${Math.min(360, dy)}px)`;
        if (dy > 8) els.playerStageCard.style.borderRadius = "26px 26px 0 0";
      });
      const finishHandleDrag = (e) => {
        if (!activeDrag || e.pointerId !== activeDrag.id) return;
        const { dy, startTime } = activeDrag;
        commitOrSnapDrag(dy, Date.now() - startTime);
      };
      els.npDragZone.addEventListener("pointerup", finishHandleDrag);
      els.npDragZone.addEventListener("pointercancel", resetSheetVisual);
    }

    els.playerStageCard.addEventListener("touchstart", (e) => {
      if (!pState.nowPlayingOpen || !e.touches.length || activeDrag) return;
      const t = e.target;
      if (t && (t.closest("input[type='range']") || t.closest(".lyrics-lines-box") || t.closest("button") || t.closest(".video-gesture-layer") || t.closest(".video-upnext-drawer"))) return;
      if (els.playerStageCard.scrollTop <= 2) {
        activeDrag = { id: "touch", startY: e.touches[0].clientY, startTime: Date.now(), dy: 0 };
        els.playerStageCard.style.transition = "none";
      }
    }, { passive: true });
    els.playerStageCard.addEventListener("touchmove", (e) => {
      if (!activeDrag || activeDrag.id !== "touch" || !e.touches.length) return;
      const dy = Math.max(0, e.touches[0].clientY - activeDrag.startY);
      activeDrag.dy = dy;
      els.playerStageCard.style.transform = `translateY(${Math.min(360, dy)}px)`;
    }, { passive: true });
    els.playerStageCard.addEventListener("touchend", () => {
      if (!activeDrag || activeDrag.id !== "touch") return;
      const { dy, startTime } = activeDrag;
      commitOrSnapDrag(dy, Date.now() - startTime);
    });
  }

  if (els.closeTasBtn) {
    els.closeTasBtn.addEventListener("click", closeTrackActionSheet);
  }
  if (els.trackActionSheet) {
    els.trackActionSheet.addEventListener("click", (e) => {
      if (e.target === els.trackActionSheet) closeTrackActionSheet();
    });
  }

  // Single-strip horizontal navigation & collapsible drawers
  if (els.playerNavStrip) {
    els.playerNavStrip.querySelectorAll("[data-player-tab]").forEach((btn) => {
      btn.addEventListener("click", () => switchSubtab(btn.getAttribute("data-player-tab")));
    });
  }
  document.querySelectorAll("[data-home-jump]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = btn.getAttribute("data-home-jump");
      if (target) switchSubtab(target);
    });
  });
  if (els.playerSearchToggleBtn) {
    els.playerSearchToggleBtn.addEventListener("click", () => setSearchDrawer(!pState.searchDrawerOpen));
  }
  if (els.playerSearchCloseBtn) {
    els.playerSearchCloseBtn.addEventListener("click", () => {
      els.librarySearchInput.value = "";
      pState.searchQuery = "";
      setSearchDrawer(false);
      renderActiveLibraryView();
    });
  }
  if (els.playerImportToggleBtn) {
    els.playerImportToggleBtn.addEventListener("click", () => setImportDrawer(!pState.importDrawerOpen));
  }
  if (els.homeEmptyImportBtn) {
    els.homeEmptyImportBtn.addEventListener("click", () => importExternalFiles(false));
  }
  if (els.homeEmptyDownloadBtn) {
    els.homeEmptyDownloadBtn.addEventListener("click", () => {
      if (typeof window.__setActiveView === "function") window.__setActiveView("download");
    });
  }
  if (els.songsFilterPills) {
    els.songsFilterPills.querySelectorAll("[data-songs-filter]").forEach((btn) => {
      btn.addEventListener("click", () => {
        pState.songsFilter = btn.getAttribute("data-songs-filter") || "all";
        renderSongsView();
      });
    });
  }

  els.librarySearchInput.addEventListener("input", () => {
    pState.searchQuery = els.librarySearchInput.value;
    renderActiveLibraryView();
  });
  els.librarySortSelect.addEventListener("change", () => {
    pState.prefs.sortBy = els.librarySortSelect.value;
    savePrefs();
    renderActiveLibraryView();
  });
  els.refreshLibraryBtn.addEventListener("click", refreshLibrary);
  els.libraryScopeBtn.addEventListener("click", () => {
    pState.prefs.libraryScope = pState.prefs.libraryScope === "app" ? "all" : "app";
    savePrefs();
    pState.currentFolderPath = "";
    pState.selectedAlbumKey = null;
    pState.selectedArtistKey = null;
    pState.selectedGenreKey = null;
    refreshLibrary();
  });
  els.albumBackBtn.addEventListener("click", () => { pState.selectedAlbumKey = null; renderAlbumsView(); });
  els.artistBackBtn.addEventListener("click", () => { pState.selectedArtistKey = null; renderArtistsView(); });
  els.genreBackBtn.addEventListener("click", () => { pState.selectedGenreKey = null; renderGenresView(); });

  if (els.grantAndroidPermBtn) {
    els.grantAndroidPermBtn.addEventListener("click", () => {
      if (window.AndroidBridge && typeof window.AndroidBridge.requestMediaPermission === "function") {
        window.AndroidBridge.requestMediaPermission();
      }
    });
  }

  if (els.addScanFolderBtn) {
    els.addScanFolderBtn.addEventListener("click", async () => {
      if (!window.pywebview || !window.pywebview.api || typeof window.pywebview.api.select_download_folder !== "function") return;
      try {
        const chosen = await window.pywebview.api.select_download_folder();
        if (!chosen) return;
        await fetch("/api/library/folders", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ path: chosen }),
        });
        await refreshLibrary();
        switchSubtab("folders");
      } catch {}
    });
  }

  els.importMediaBtn.addEventListener("click", () => importExternalFiles(false));
  els.tagExternalBtn.addEventListener("click", () => importExternalFiles(true));
  els.metaPickOtherFileBtn.addEventListener("click", () => importExternalFiles(true));
  els.importMediaInput.addEventListener("change", () => handleFileInputUpload(els.importMediaInput.files));

  els.createPlaylistForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const name = els.newPlaylistName.value.trim();
    if (!name) return;
    const resp = await fetch("/api/library/playlists", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name, kind: els.newPlaylistKind.value, items: [] }),
    });
    if (resp.ok) {
      const data = await resp.json();
      els.newPlaylistName.value = "";
      pState.selectedPlaylistId = data.playlist?.id || null;
      await refreshLibrary();
    }
  });
  els.importM3uBtn.addEventListener("click", () => {
    els.importM3uInput.value = "";
    els.importM3uInput.click();
  });
  els.importM3uInput.addEventListener("change", () => {
    const f = els.importM3uInput.files && els.importM3uInput.files[0];
    if (f) importM3uFile(f);
  });

  els.playPlaylistAllBtn.addEventListener("click", () => {
    const pl = pState.playlists.find((p) => p.id === pState.selectedPlaylistId);
    const tracks = pl ? resolvePlaylistTracks(pl) : [];
    if (tracks.length) playTrackItem(tracks[0], tracks);
  });
  els.playPlaylistShuffleBtn.addEventListener("click", () => {
    const pl = pState.playlists.find((p) => p.id === pState.selectedPlaylistId);
    const tracks = pl ? resolvePlaylistTracks(pl) : [];
    if (tracks.length) {
      pState.shuffle = true;
      els.playerShuffleBtn.classList.add("is-active");
      playTrackItem(tracks[Math.floor(Math.random() * tracks.length)], tracks);
    }
  });
  els.exportPlaylistM3uBtn.addEventListener("click", () => {
    const pl = pState.playlists.find((p) => p.id === pState.selectedPlaylistId);
    if (pl) exportPlaylistM3u(pl);
  });
  els.renamePlaylistBtn.addEventListener("click", async () => {
    const pl = pState.playlists.find((p) => p.id === pState.selectedPlaylistId);
    if (!pl) return;
    const next = window.prompt("Nuevo nombre de la lista:", pl.name);
    if (next && next.trim()) await updatePlaylistRemote(pl.id, { name: next.trim() });
  });
  els.deletePlaylistBtn.addEventListener("click", async () => {
    const pl = pState.playlists.find((p) => p.id === pState.selectedPlaylistId);
    if (!pl) return;
    const resp = await fetch(`/api/library/playlists/${encodeURIComponent(pl.id)}`, { method: "DELETE" });
    if (resp.ok) {
      pState.selectedPlaylistId = null;
      await refreshLibrary();
    }
  });

  els.eqEnabledSwitch.addEventListener("change", () => {
    ensureAudioGraph();
    pState.prefs.eqEnabled = els.eqEnabledSwitch.checked;
    savePrefs();
    syncEqAudioNodes();
  });
  els.eqLimiterSwitch.addEventListener("change", () => {
    ensureAudioGraph();
    pState.prefs.eqLimiter = els.eqLimiterSwitch.checked;
    savePrefs();
    syncEqAudioNodes();
  });
  els.eqResetBtn.addEventListener("click", () => {
    pState.prefs.eqBalance = 0;
    applyEqPreset("flat");
  });
  els.eqPreampSlider.addEventListener("input", () => {
    ensureAudioGraph();
    const val = Number(els.eqPreampSlider.value);
    pState.prefs.eqPreamp = val;
    els.eqPreampVal.textContent = `${val > 0 ? "+" : ""}${val.toFixed(1)} dB`;
    savePrefs();
    syncEqAudioNodes();
  });
  els.eqBalanceSlider.addEventListener("input", () => {
    ensureAudioGraph();
    const val = Number(els.eqBalanceSlider.value);
    pState.prefs.eqBalance = val;
    els.eqBalanceVal.textContent = formatBalanceLabel(val);
    savePrefs();
    syncEqAudioNodes();
  });
  els.eqQuickTweaks.querySelectorAll("[data-eq-tweak]").forEach((btn) => {
    btn.addEventListener("click", () => applyQuickTweak(btn.getAttribute("data-eq-tweak")));
  });

  els.nowPlayingThemePills.querySelectorAll("[data-np-theme]").forEach((btn) => {
    btn.addEventListener("click", () => {
      pState.prefs.nowPlayingTheme = btn.getAttribute("data-np-theme") || "glass";
      savePrefs();
      applyPlayerCustomStyles();
    });
  });
  els.playerAccentSwatches.querySelectorAll(".accent-swatch").forEach((sw) => {
    sw.addEventListener("click", () => {
      pState.prefs.accentColor = sw.getAttribute("data-accent") || "#ff2d55";
      pState.prefs.dynamicColor = false;
      savePrefs();
      applyPlayerCustomStyles();
    });
  });
  els.visualizerStylePills.querySelectorAll("[data-vis-style]").forEach((btn) => {
    btn.addEventListener("click", () => {
      pState.prefs.visualizerStyle = btn.getAttribute("data-vis-style") || "bars";
      savePrefs();
      applyPlayerCustomStyles();
      renderVisualizerFrame();
    });
  });
  els.prefDynamicColor.addEventListener("change", () => {
    pState.prefs.dynamicColor = els.prefDynamicColor.checked;
    savePrefs();
    applyPlayerCustomStyles();
  });
  els.prefAmoledMode.addEventListener("change", () => {
    const nextTheme = els.prefAmoledMode.checked ? "amoled" : "dark";
    if (typeof window.__applyAppTheme === "function") window.__applyAppTheme(nextTheme, true);
  });
  els.prefFadeSwitch.addEventListener("change", () => {
    pState.prefs.fadeEnabled = els.prefFadeSwitch.checked;
    savePrefs();
  });
  els.prefFadeMsSelect.addEventListener("change", () => {
    pState.prefs.fadeDurationMs = Number(els.prefFadeMsSelect.value || 450);
    savePrefs();
  });
  els.prefAmbientBg.addEventListener("change", () => {
    pState.prefs.ambientBg = els.prefAmbientBg.checked;
    savePrefs();
    applyPlayerCustomStyles();
  });
  els.prefAutoAdvance.addEventListener("change", () => {
    pState.prefs.autoAdvance = els.prefAutoAdvance.checked;
    savePrefs();
  });
  els.prefMiniPlayer.addEventListener("change", () => {
    pState.prefs.miniPlayerEnabled = els.prefMiniPlayer.checked;
    savePrefs();
    syncMiniPlayerVisibility();
  });

  els.closeMetadataModalBtn.addEventListener("click", () => { els.metadataModal.hidden = true; });
  els.metaAutoSearchBtn.addEventListener("click", searchMetadataAuto);
  els.metaApplyBtn.addEventListener("click", applyMetadataChanges);
  els.metaCoverUrl.addEventListener("input", () => {
    const u = els.metaCoverUrl.value.trim();
    pState.metaCoverBase64 = null;
    if (u) setCoverPreviewSrc(`/api/thumbnail?url=${encodeURIComponent(u)}`);
  });
  els.metaCoverFileInput.addEventListener("change", () => {
    const file = els.metaCoverFileInput.files && els.metaCoverFileInput.files[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      pState.metaCoverBase64 = String(reader.result || "");
      els.metaCoverUrl.value = "";
      setCoverPreviewSrc(pState.metaCoverBase64);
    };
    reader.readAsDataURL(file);
  });

  els.closeAddToPlModalBtn.addEventListener("click", () => { els.addToPlaylistModal.hidden = true; });
  els.quickAddPlaylistForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const name = els.quickAddPlName.value.trim();
    if (!name || !pState.addToPlTrackPath) return;
    const item = pState.library.find((i) => i.path === pState.addToPlTrackPath);
    const kind = item?.kind === "video" ? "video" : "audio";
    const resp = await fetch("/api/library/playlists", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name, kind, items: [pState.addToPlTrackPath] }),
    });
    if (resp.ok) {
      els.quickAddPlName.value = "";
      els.addToPlaylistModal.hidden = true;
      await refreshLibrary();
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      if (els.trackActionSheet && !els.trackActionSheet.hidden) {
        closeTrackActionSheet();
        return;
      }
      if (pState.nowPlayingOpen) {
        closeNowPlayingSheet();
        return;
      }
    }
    if (
      (pState.activeView !== "player" && !pState.nowPlayingOpen) ||
      !els.metadataModal.hidden ||
      !els.addToPlaylistModal.hidden ||
      !els.queueModal.hidden ||
      !els.lyricsModal.hidden ||
      !els.trackInfoModal.hidden ||
      (els.trackActionSheet && !els.trackActionSheet.hidden)
    ) return;
    const tag = (e.target && e.target.tagName) || "";
    if (["INPUT", "TEXTAREA", "SELECT"].includes(tag)) return;
    if (e.code === "Space") {
      e.preventDefault();
      togglePlayPause("toggle");
    } else if (e.code === "ArrowRight") {
      seekDelta(10);
    } else if (e.code === "ArrowLeft") {
      seekDelta(-10);
    } else if (e.key && e.key.toLowerCase() === "m") {
      els.playerMuteBtn.click();
    }
  });

  renderEqUI();
  applyPlayerCustomStyles();
  applyVideoFit();

  window.ExclaimPlayer = {
    refreshLibrary,
    openNowPlaying: openNowPlayingSheet,
    closeNowPlaying: closeNowPlayingSheet,
    openExternalMetadataModal(item, cfg) {
      openMetadataModal(item, cfg);
    },
    openExternalBatchMetadataModal(items, label, cfg) {
      openBatchMetadataModal(items, label, cfg);
    },
    onViewActivated() {
      refreshLibrary();
      syncMiniPlayerVisibility();
    },
    onViewChanged(view) {
      pState.activeView = view;
      syncMiniPlayerVisibility();
    },
    onThemeChanged(theme) {
      if (els.prefAmoledMode) els.prefAmoledMode.checked = theme === "amoled";
    },
    handleRemoteCommand(cmd) {
      if (cmd === "play") togglePlayPause("play");
      else if (cmd === "pause") togglePlayPause("pause");
      else if (cmd === "toggle") togglePlayPause("toggle");
      else if (cmd === "next") playNext(false);
      else if (cmd === "prev") playPrev();
    },
    async playPath(targetPath) {
      await refreshLibrary();
      const found = pState.library.find((i) => i.path === targetPath);
      if (found) {
        if (typeof window.__setActiveView === "function") window.__setActiveView("player");
        playTrackItem(found, pState.library, false, { openSheet: true });
      }
    },
  };
})();
