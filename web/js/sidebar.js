// Sidebar: Workspace Switcher, Favorites, Infinite Nested Page Tree with Drag-Drop, and Trash

import { dispatch } from './api.js';
import {
  state,
  escapeHtml,
  getPageEmoji,
  openPopover,
  closePopover,
  showToast,
  promptDialog,
} from './state.js';

let draggedPageId = null;

export function renderSidebar(callbacks) {
  const ws = state.activeWorkspace;
  if (ws) {
    document.getElementById('workspace-icon').textContent = ws.icon || '🧭';
    document.getElementById('workspace-name').textContent = ws.name;
  }

  // Favorites
  const favPages = state.allPages.filter((p) => p.is_favorite && !p.deleted_at && !p.database_id);
  const favSec = document.getElementById('favorites-section');
  const favList = document.getElementById('favorites-list');
  if (favPages.length > 0) {
    favSec.classList.remove('hidden');
    favList.innerHTML = '';
    for (const p of favPages) {
      favList.appendChild(createTreeRow(p, 0, false, callbacks));
    }
  } else {
    favSec.classList.add('hidden');
  }

  // Nested page tree
  const treeEl = document.getElementById('page-tree');
  treeEl.innerHTML = '';
  for (const node of state.pageTree) {
    renderTreeNode(node, 0, treeEl, callbacks);
  }

  // Trash badge
  const trashBadge = document.getElementById('trash-count-badge');
  if (state.trashPages.length > 0) {
    trashBadge.textContent = String(state.trashPages.length);
    trashBadge.classList.remove('hidden');
  } else {
    trashBadge.classList.add('hidden');
  }
}

function renderTreeNode(node, depth, container, callbacks) {
  const hasChildren = node.children && node.children.length > 0;
  if (hasChildren && state.expandedPages.size === 0 && depth === 0) {
    state.expandedPages.add(node.page.id);
  }
  const row = createTreeRow(node.page, depth, hasChildren, callbacks);
  container.appendChild(row);

  if (hasChildren && state.expandedPages.has(node.page.id)) {
    for (const child of node.children) {
      renderTreeNode(child, depth + 1, container, callbacks);
    }
  }
}

function createTreeRow(page, depth, hasChildren, callbacks) {
  const row = document.createElement('div');
  row.className = `tree-row ${state.currentPageId === page.id ? 'active' : ''}`;
  row.style.paddingLeft = `${8 + depth * 16}px`;
  row.draggable = true;
  row.dataset.pageId = page.id;

  const expanded = state.expandedPages.has(page.id);
  row.innerHTML = `
    <button class="tree-caret ${expanded ? 'expanded' : ''} ${hasChildren ? '' : 'empty'}" title="Toggle subpages">▸</button>
    <span class="tree-icon">${escapeHtml(getPageEmoji(page.icon))}</span>
    <span class="tree-title">${escapeHtml(page.title || 'Untitled')}</span>
    <div class="tree-actions">
      <button class="icon-btn tiny btn-subpage" title="Add subpage">+</button>
      <button class="icon-btn tiny btn-more" title="Actions">•••</button>
    </div>
  `;

  row.querySelector('.tree-caret').addEventListener('click', (e) => {
    e.stopPropagation();
    if (state.expandedPages.has(page.id)) state.expandedPages.delete(page.id);
    else state.expandedPages.add(page.id);
    renderSidebar(callbacks);
  });

  row.addEventListener('click', () => {
    callbacks.selectPage(page.id);
  });

  row.querySelector('.btn-subpage').addEventListener('click', async (e) => {
    e.stopPropagation();
    state.expandedPages.add(page.id);
    await callbacks.createPage(page.id);
  });

  row.querySelector('.btn-more').addEventListener('click', (e) => {
    e.stopPropagation();
    openPopover(e.currentTarget, (pop) => {
      pop.innerHTML = `
        <button class="menu-item" data-act="fav"><span class="menu-item-icon">★</span><span>${page.is_favorite ? 'Remove from Favorites' : 'Add to Favorites'}</span></button>
        <button class="menu-item" data-act="dup"><span class="menu-item-icon">⧉</span><span>Duplicate</span></button>
        <button class="menu-item" data-act="sub"><span class="menu-item-icon">+</span><span>Add subpage</span></button>
        <div class="menu-divider"></div>
        <button class="menu-item danger" data-act="del"><span class="menu-item-icon">⌫</span><span>Move to Trash</span></button>
      `;
      pop.querySelector('[data-act="fav"]').onclick = async () => {
        closePopover();
        await dispatch('update_page', { page_id: page.id, patch: { is_favorite: !page.is_favorite } });
        await callbacks.refreshWorkspace();
      };
      pop.querySelector('[data-act="dup"]').onclick = async () => {
        closePopover();
        const copy = await dispatch('duplicate_page', { page_id: page.id });
        await callbacks.refreshWorkspace();
        await callbacks.selectPage(copy.id);
        showToast('Page duplicated');
      };
      pop.querySelector('[data-act="sub"]').onclick = async () => {
        closePopover();
        state.expandedPages.add(page.id);
        await callbacks.createPage(page.id);
      };
      pop.querySelector('[data-act="del"]').onclick = async () => {
        closePopover();
        await dispatch('soft_delete_page', { page_id: page.id });
        showToast('Moved to Trash');
        await callbacks.refreshWorkspace(true);
      };
    });
  });

  // Drag & Drop nesting
  row.addEventListener('dragstart', (e) => {
    draggedPageId = page.id;
    e.dataTransfer.effectAllowed = 'move';
    e.dataTransfer.setData('text/plain', page.id);
  });
  row.addEventListener('dragover', (e) => {
    if (!draggedPageId || draggedPageId === page.id) return;
    e.preventDefault();
    row.classList.add('drag-over');
  });
  row.addEventListener('dragleave', () => row.classList.remove('drag-over'));
  row.addEventListener('drop', async (e) => {
    e.preventDefault();
    row.classList.remove('drag-over');
    if (!draggedPageId || draggedPageId === page.id) return;
    try {
      await dispatch('update_page', {
        page_id: draggedPageId,
        patch: { parent_id: page.id },
      });
      state.expandedPages.add(page.id);
      await callbacks.refreshWorkspace();
      showToast('Moved page inside ' + (page.title || 'Untitled'));
    } catch (err) {
      showToast(err.message, 'error');
    } finally {
      draggedPageId = null;
    }
  });

  return row;
}

export function openWorkspaceSwitcher(anchorEl, callbacks) {
  openPopover(anchorEl, (pop) => {
    pop.innerHTML = `<div class="menu-section-label">Workspaces</div>`;
    for (const ws of state.workspaces) {
      const btn = document.createElement('button');
      btn.className = `menu-item ${state.activeWorkspace?.id === ws.id ? 'selected' : ''}`;
      btn.innerHTML = `<span class="menu-item-icon">${escapeHtml(ws.icon || '🧭')}</span><span class="menu-item-body"><div class="menu-item-title">${escapeHtml(ws.name)}</div></span>`;
      btn.onclick = async () => {
        closePopover();
        await callbacks.switchWorkspace(ws.id);
      };
      pop.appendChild(btn);
    }
    const div = document.createElement('div');
    div.className = 'menu-divider';
    pop.appendChild(div);

    const createBtn = document.createElement('button');
    createBtn.className = 'menu-item';
    createBtn.innerHTML = `<span class="menu-item-icon">+</span><span>New workspace</span>`;
    createBtn.onclick = async () => {
      closePopover();
      const name = await promptDialog('Workspace name:');
      if (!name || !name.trim()) return;
      const ws = await dispatch('create_workspace', { name: name.trim(), icon: '🗂️', description: null });
      await dispatch('create_page', {
        workspace_id: ws.id,
        parent_id: null,
        title: 'Home',
        icon: { kind: 'emoji', emoji: '🏠' },
        cover: null,
        initial_blocks: null,
      });
      await callbacks.switchWorkspace(ws.id);
      showToast(`Created workspace "${ws.name}"`);
    };
    pop.appendChild(createBtn);
  });
}

export function openTrashPopover(anchorEl, callbacks) {
  openPopover(anchorEl, (pop) => {
    pop.innerHTML = `<div class="menu-section-label">Trash (${state.trashPages.length})</div>`;
    if (state.trashPages.length === 0) {
      const empty = document.createElement('div');
      empty.style.cssText = 'padding:14px 10px;font-size:13px;color:var(--text-muted);';
      empty.textContent = 'Trash is empty.';
      pop.appendChild(empty);
      return;
    }
    for (const p of state.trashPages) {
      const row = document.createElement('div');
      row.style.cssText = 'display:flex;align-items:center;justify-content:space-between;gap:8px;padding:6px 8px;border-radius:6px;';
      row.innerHTML = `
        <span style="font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(getPageEmoji(p.icon))} ${escapeHtml(p.title || 'Untitled')}</span>
        <span style="display:flex;gap:4px;flex-shrink:0;">
          <button class="btn btn-sm" data-act="restore" title="Restore">↩</button>
          <button class="btn btn-sm btn-danger" data-act="purge" title="Delete permanently">✕</button>
        </span>
      `;
      row.querySelector('[data-act="restore"]').onclick = async () => {
        await dispatch('restore_page', { page_id: p.id });
        closePopover();
        await callbacks.refreshWorkspace();
        await callbacks.selectPage(p.id);
        showToast('Page restored', 'success');
      };
      row.querySelector('[data-act="purge"]').onclick = async () => {
        await dispatch('purge_page', { page_id: p.id });
        closePopover();
        await callbacks.refreshWorkspace();
        showToast('Permanently deleted');
      };
      pop.appendChild(row);
    }
  });
}
