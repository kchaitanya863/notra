// Notra Web Application Entrypoint — Bootstrap, Live WebSocket Sync & Keyboard Shortcuts

import { dispatch, connectEventStream, setBeforeDispatch } from './api.js';
import { openLocalSettings as openSyncModal } from './local-ui.js';
import {
  state,
  closePopover,
  closeModal,
  showToast,
} from './state.js';
import { renderSidebar, openWorkspaceSwitcher, openTrashPopover } from './sidebar.js';
import {
  renderPageBundle,
  setupSelectionToolbar,
  closeSlashMenu,
  closeMentionMenu,
  focusBlock,
  flushEditorSaves,
  hasPendingEditorSaves,
  configureEditorDrafts,
  recoverEditorDrafts,
} from './editor.js';
import {
  openSearchModal,
  openTemplatesModal,
  openGraphModal,
  openImportMarkdownModal,
  openCommentsDrawer,
  openHistoryDrawer,
  openRowSidePeek,
  openPageSettingsMenu,
  closeRightDrawer,
} from './modals.js';

const callbacks = {
  selectPage,
  createPage,
  refreshWorkspace,
  reloadCurrentPage,
  switchWorkspace,
  refreshSyncStatus,
  renderSyncBadges,
  openCommentsDrawer: (blockId) => openCommentsDrawer(state.currentPageId, blockId, callbacks),
  openRowPeek: (db, row) => openRowSidePeek(db, row, callbacks),
};

async function init() {
  setBeforeDispatch(flushEditorSaves);
  window.__notraFlushAndClose = async () => {
    try {
      await flushEditorSaves();
      await window.__TAURI__.core.invoke('finish_close');
    } catch (error) {
      showToast(`Cannot close while edits are unsaved: ${error.message}`, 'error');
    }
  };
  window.addEventListener('beforeunload', (event) => {
    if (hasPendingEditorSaves()) {
      event.preventDefault();
      event.returnValue = '';
    }
  });
  if (window.__NOTRA_MACOS__ && !localStorage.getItem('notra_theme')) {
    state.theme = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  applyTheme(state.theme);
  setupSelectionToolbar();
  bindChromeEvents();
  bindGlobalShortcuts();
  setupMacosDesktopChrome();

  try {
    // Ensure starter workspace exists on fresh DB
    await dispatch('ensure_seeded');
    const localStatus = await dispatch('local', { operation: { action: 'status' } });
    state.localStatus = localStatus;
    configureEditorDrafts(localStatus.instance_id);
    try { await recoverEditorDrafts(); } catch (error) { showToast(`Draft recovery needs attention: ${error.message}`, 'error'); }
    state.workspaces = await dispatch('list_workspaces');
    const savedWs = localStorage.getItem('notra_active_ws');
    state.activeWorkspace =
      state.workspaces.find((w) => w.id === savedWs) || state.workspaces[0];

    await refreshWorkspace(true);
    await refreshSyncStatus();

    // Connect live WebSocket event stream for real-time cross-tab / sync updates
    connectEventStream(async (evt) => {
      if (evt.event === 'sync_status_changed' && evt.status) {
        state.syncStatus = evt.status;
        renderSyncBadges();
      } else if (evt.event === 'sync_completed') {
        await refreshWorkspace();
        await reloadCurrentPage();
        await refreshSyncStatus();
      }
    });
  } catch (err) {
    showToast(`Initialization failed: ${err.message}`, 'error');
  }
}

async function switchWorkspace(wsId) {
  try {
    await flushEditorSaves();
  } catch (_) {
    return;
  }
  state.workspaces = await dispatch('list_workspaces');
  state.activeWorkspace = state.workspaces.find((w) => w.id === wsId) || state.workspaces[0];
  localStorage.setItem('notra_active_ws', state.activeWorkspace.id);
  state.currentPageId = null;
  await refreshWorkspace(true);
}

async function refreshWorkspace(autoSelectFirst = false) {
  if (!state.activeWorkspace) return;
  const wsId = state.activeWorkspace.id;
  const [tree, pages, trash] = await Promise.all([
    dispatch('get_page_tree', { workspace_id: wsId }),
    dispatch('list_pages', { workspace_id: wsId, include_deleted: false }),
    dispatch('list_trash', { workspace_id: wsId }),
  ]);
  state.pageTree = tree;
  state.allPages = pages;
  state.trashPages = trash;

  // Check if current page still exists and isn't trashed
  const exists = pages.some((p) => p.id === state.currentPageId);
  if ((autoSelectFirst || !exists) && pages.length > 0) {
    const savedPage = localStorage.getItem('notra_active_page');
    const preferred =
      pages.find((p) => p.id === savedPage && !p.database_id) ||
      pages.find((p) => !p.parent_id && p.is_favorite && !p.database_id) ||
      pages.find((p) => p.is_favorite && !p.database_id) ||
      pages.find((p) => !p.database_id) ||
      pages[0];
    if (preferred) {
      await selectPage(preferred.id);
    }
  } else {
    renderSidebar(callbacks);
  }
}

async function selectPage(pageId) {
  try {
    await flushEditorSaves();
  } catch (_) {
    return;
  }
  state.currentPageId = pageId;
  localStorage.setItem('notra_active_page', pageId);
  closeSlashMenu();
  closeMentionMenu();
  closePopover();
  renderSidebar(callbacks);
  await reloadCurrentPage();
}

async function reloadCurrentPage(focusBlockId = null) {
  if (!state.currentPageId) return;
  try {
    await flushEditorSaves();
    const bundle = await dispatch('get_page_bundle', { page_id: state.currentPageId });
    state.currentBundle = bundle;
    renderPageBundle(bundle, callbacks);
    if (focusBlockId) {
      setTimeout(() => focusBlock(focusBlockId, true), 15);
    }
  } catch (err) {
    showToast(err.message, 'error');
  }
}

async function createPage(parentId = null) {
  if (!state.activeWorkspace) return;
  const page = await dispatch('create_page', {
    workspace_id: state.activeWorkspace.id,
    parent_id: parentId,
    title: 'Untitled',
    icon: null,
    cover: null,
    initial_blocks: [{ type: 'paragraph', rich_text: [], color: 'default' }],
  });
  await refreshWorkspace();
  await selectPage(page.id);
  await refreshSyncStatus();
  const titleEl = document.getElementById('page-title-input');
  titleEl.focus();
  document.execCommand('selectAll', false, null);
}

async function refreshSyncStatus() {
  try {
    state.syncStatus = await dispatch('sync_status');
    renderSyncBadges();
  } catch (_) {}
}

function renderSyncBadges() {
  const s = state.syncStatus;
  if (!s) return;

  // Offline toggle pill
  const offBtn = document.getElementById('btn-offline-toggle');
  const offLbl = document.getElementById('offline-toggle-label');
  offBtn.classList.toggle('is-offline', Boolean(s.offline_mode));
  offLbl.textContent = s.offline_mode ? 'Network paused' : 'Local';

  // Sync status chip
  const syncChip = document.getElementById('btn-sync-chip');
  const syncLbl = document.getElementById('sync-chip-label');
  syncChip.classList.remove('is-offline', 'is-synced', 'is-error');

  const dot = document.getElementById('sidebar-sync-dot');
  dot.className = 'status-dot';

  syncLbl.textContent = 'Storage & Backups';
  dot.classList.add('dot-local');
  document.getElementById('sidebar-pending-badge').classList.add('hidden');
}

function applyTheme(theme) {
  state.theme = theme;
  document.documentElement.setAttribute('data-theme', theme);
  localStorage.setItem('notra_theme', theme);
  if (window.__NOTRA_MACOS__ && window.webkit?.messageHandlers?.notraNative) {
    window.webkit.messageHandlers.notraNative.postMessage({ type: 'themeChanged', theme });
  }
}

function toggleSidebar() {
  state.sidebarCollapsed = !state.sidebarCollapsed;
  document.getElementById('sidebar').classList.toggle('collapsed', state.sidebarCollapsed);
  document.getElementById('sidebar-expand-btn').classList.toggle('hidden', !state.sidebarCollapsed);
}

function bindChromeEvents() {
  document.getElementById('workspace-switcher-btn').onclick = (e) =>
    openWorkspaceSwitcher(e.currentTarget, callbacks);
  document.getElementById('sidebar-collapse-btn').onclick = toggleSidebar;
  document.getElementById('sidebar-expand-btn').onclick = toggleSidebar;

  document.getElementById('btn-open-search').onclick = () => openSearchModal(callbacks);
  document.getElementById('btn-open-templates').onclick = () => openTemplatesModal(callbacks);
  document.getElementById('btn-open-graph').onclick = () => openGraphModal(callbacks);
  document.getElementById('btn-open-sync').onclick = () => openSyncModal(callbacks);
  document.getElementById('btn-open-import').onclick = () => openImportMarkdownModal(callbacks);
  document.getElementById('btn-open-trash').onclick = (e) => openTrashPopover(e.currentTarget, callbacks);

  document.getElementById('btn-new-root-page').onclick = () => createPage(null);
  document.getElementById('btn-new-page-footer').onclick = () => createPage(null);

  document.getElementById('btn-offline-toggle').onclick = async () => {
    const nextOffline = !state.syncStatus?.offline_mode;
    const st = await dispatch('set_offline_mode', { offline: nextOffline });
    state.syncStatus = st;
    renderSyncBadges();
    showToast(nextOffline ? 'Network activity paused. Editing stays local.' : 'Optional webhook delivery enabled. Editing stays local.');
  };

  document.getElementById('btn-sync-chip').onclick = () => openSyncModal(callbacks);

  document.getElementById('btn-favorite-page').onclick = async () => {
    if (!state.currentBundle) return;
    const p = state.currentBundle.page;
    await dispatch('update_page', { page_id: p.id, patch: { is_favorite: !p.is_favorite } });
    await refreshWorkspace();
    await reloadCurrentPage();
  };

  document.getElementById('btn-comments-drawer').onclick = () => {
    if (state.drawerMode === 'comments') closeRightDrawer();
    else openCommentsDrawer(state.currentPageId, null, callbacks);
  };
  document.getElementById('btn-add-comment-top').onclick = () =>
    openCommentsDrawer(state.currentPageId, null, callbacks);

  document.getElementById('btn-history-drawer').onclick = () => {
    if (state.drawerMode === 'history') closeRightDrawer();
    else openHistoryDrawer(state.currentPageId, callbacks);
  };

  document.getElementById('btn-theme-toggle').onclick = () =>
    applyTheme(state.theme === 'dark' ? 'light' : 'dark');

  document.getElementById('btn-page-menu').onclick = (e) => {
    if (state.currentBundle) openPageSettingsMenu(e.currentTarget, state.currentBundle.page, callbacks);
  };

  document.getElementById('drawer-close-btn').onclick = closeRightDrawer;

  document.getElementById('backlinks-toggle').onclick = () => {
    const list = document.getElementById('backlinks-list');
    const caret = document.querySelector('.backlinks-caret');
    const hidden = list.classList.toggle('hidden');
    caret.textContent = hidden ? '▸' : '▾';
  };

  // Close popovers & modals when clicking outside
  document.addEventListener('click', (e) => {
    const pop = document.getElementById('context-popover');
    if (!pop.classList.contains('hidden') && !pop.contains(e.target) && !e.target.closest('button')) {
      closePopover();
    }
    const slash = document.getElementById('slash-menu');
    if (!slash.classList.contains('hidden') && !slash.contains(e.target) && !e.target.closest('.gutter-btn')) {
      closeSlashMenu();
    }
  });

  document.getElementById('modal-backdrop').addEventListener('click', (e) => {
    if (e.target.id === 'modal-backdrop') closeModal();
  });
}

function bindGlobalShortcuts() {
  document.addEventListener('keydown', (e) => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      openSearchModal(callbacks);
    } else if (mod && e.key === '\\') {
      e.preventDefault();
      toggleSidebar();
    } else if (mod && e.shiftKey && e.key.toLowerCase() === 'l') {
      e.preventDefault();
      applyTheme(state.theme === 'dark' ? 'light' : 'dark');
    } else if (e.key === 'Escape') {
      closeModal();
      closePopover();
      closeSlashMenu();
      closeMentionMenu();
    }
  });
}

function setupMacosDesktopChrome() {
  if (!window.__NOTRA_MACOS__) return;
  const native = window.webkit?.messageHandlers?.notraNative;
  if (!native) return;

  const interactiveSelector = 'button, a, input, select, textarea, [contenteditable="true"]';
  const topbar = document.querySelector('.topbar');
  const sidebarHeader = document.querySelector('.sidebar-header');
  const sidebar = document.getElementById('sidebar');

  const onDragMouseDown = (e) => {
    if (e.button !== 0 || e.detail !== 1) return;
    if (e.target.closest(interactiveSelector)) return;
    native.postMessage({ type: 'dragWindow' });
  };

  const onZoomDblClick = (e) => {
    if (e.target.closest(interactiveSelector)) return;
    native.postMessage({ type: 'toggleZoom' });
  };

  if (topbar) {
    topbar.addEventListener('mousedown', onDragMouseDown);
    topbar.addEventListener('dblclick', onZoomDblClick);
  }
  if (sidebarHeader) {
    sidebarHeader.addEventListener('mousedown', onDragMouseDown);
    sidebarHeader.addEventListener('dblclick', onZoomDblClick);
  }
  if (sidebar) {
    sidebar.addEventListener('mousedown', (e) => {
      if (e.clientY > 34) return;
      onDragMouseDown(e);
    });
    sidebar.addEventListener('dblclick', (e) => {
      if (e.clientY > 34) return;
      onZoomDblClick(e);
    });
  }
}

window.__notraDesktop = {
  newPage: () => createPage(null),
  openSearch: () => openSearchModal(callbacks),
  openTemplates: () => openTemplatesModal(callbacks),
  openGraph: () => openGraphModal(callbacks),
  openSync: () => openSyncModal(callbacks),
  openImport: () => openImportMarkdownModal(callbacks),
  toggleSidebar: () => toggleSidebar(),
  toggleTheme: () => applyTheme(state.theme === 'dark' ? 'light' : 'dark'),
  getTheme: () => state.theme,
};

init();
