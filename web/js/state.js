// Shared Client State, UI Popover/Modal Helpers, Curated Palettes & Utilities

export const state = {
  workspaces: [],
  activeWorkspace: null,
  pageTree: [],
  allPages: [],
  trashPages: [],
  currentPageId: null,
  currentBundle: null,
  syncStatus: null,
  expandedPages: new Set(),
  sidebarCollapsed: false,
  theme: localStorage.getItem('notra_theme') || 'light',
  drawerMode: null, // null | 'comments' | 'history' | 'peek'
  peekPageId: null,
  peekDatabaseId: null,
  peekRowId: null,
  activeDbViews: new Map(), // database_id -> view_id
  dbCalendarMonths: new Map(), // database_id -> { year, month }
  dbFilterDrafts: new Map(), // database_id -> FilterGroup
  dbSortDrafts: new Map(), // database_id -> SortRule[]
};

export const EMOJI_PALETTE = [
  '✨', '📝', '📚', '🧭', '🚀', '🦀', '⚡', '☁️',
  '🗺️', '🗓️', '📐', '💡', '🔥', '🎯', '✅', '📌',
  '📊', '🧩', '💻', '📱', '🌿', '☀️', '🎨', '🔬',
  '🛠️', '💬', '🔒', '🗃️', '📎', '🧠', '🏆', '🌍',
];

export const COVER_GRADIENTS = [
  { name: 'Warm Sand', css: 'linear-gradient(120deg, #f6ece3 0%, #e7eef7 52%, #e6f2ec 100%)' },
  { name: 'Sky Mist', css: 'linear-gradient(120deg, #e0f2fe 0%, #fef3c7 100%)' },
  { name: 'Rose Quartz', css: 'linear-gradient(125deg, #f3e7e9 0%, #e3eeff 100%)' },
  { name: 'Sage Leaf', css: 'linear-gradient(120deg, #d4fc79 0%, #96e6a1 100%)' },
  { name: 'Amber Dusk', css: 'linear-gradient(120deg, #f6d365 0%, #fda085 100%)' },
  { name: 'Slate Calm', css: 'linear-gradient(135deg, #d7d2cc 0%, #304352 100%)' },
  { name: 'Ocean Fog', css: 'linear-gradient(135deg, #89f7fe 0%, #66a6ff 100%)' },
  { name: 'Linen Paper', css: 'linear-gradient(120deg, #fdfbfb 0%, #ebedee 100%)' },
  { name: 'Terracotta', css: 'linear-gradient(135deg, #e6b980 0%, #eacda3 100%)' },
];

export function escapeHtml(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

export function getPageEmoji(icon) {
  if (!icon) return '📄';
  if (icon.kind === 'emoji' && icon.emoji) return icon.emoji;
  return '📄';
}

export function showToast(message, variant = 'info') {
  const container = document.getElementById('toast-container');
  const el = document.createElement('div');
  el.className = `toast ${variant}`;
  el.textContent = message;
  container.appendChild(el);
  setTimeout(() => {
    el.style.opacity = '0';
    el.style.transition = 'opacity 180ms';
    setTimeout(() => el.remove(), 200);
  }, 3000);
}

export function openPopover(anchorEl, renderFn, alignRight = false) {
  const pop = document.getElementById('context-popover');
  pop.innerHTML = '';
  renderFn(pop);
  pop.classList.remove('hidden');

  const rect = anchorEl.getBoundingClientRect();
  const popRect = pop.getBoundingClientRect();
  let left = alignRight ? rect.right - popRect.width : rect.left;
  let top = rect.bottom + 6;

  if (left + popRect.width > window.innerWidth - 12) {
    left = window.innerWidth - popRect.width - 12;
  }
  if (left < 12) left = 12;
  if (top + popRect.height > window.innerHeight - 12) {
    top = Math.max(12, rect.top - popRect.height - 6);
  }
  pop.style.left = `${left}px`;
  pop.style.top = `${top}px`;
}

export function closePopover() {
  const pop = document.getElementById('context-popover');
  pop.classList.add('hidden');
  pop.innerHTML = '';
}

export function openModal(title, renderBodyFn, { wide = false } = {}) {
  const backdrop = document.getElementById('modal-backdrop');
  const dialog = document.getElementById('modal-dialog');
  dialog.className = `modal-dialog ${wide ? 'wide' : ''}`;
  dialog.innerHTML = `
    <div class="modal-header">
      <h2>${escapeHtml(title)}</h2>
      <button class="icon-btn tiny" id="modal-close-x" title="Close (Esc)">✕</button>
    </div>
    <div class="modal-body" id="modal-body-slot"></div>
  `;
  backdrop.classList.remove('hidden');
  dialog.querySelector('#modal-close-x').addEventListener('click', closeModal);
  const slot = dialog.querySelector('#modal-body-slot');
  renderBodyFn(slot);
}

export function closeModal() {
  document.getElementById('modal-backdrop').classList.add('hidden');
  document.getElementById('modal-dialog').innerHTML = '';
}

function showDialog(message, { input = false, initialValue = '', title = 'Notra', confirmLabel = 'OK', secret = false, cancel = true } = {}) {
  return new Promise((resolve) => {
    const dialog = document.createElement('dialog');
    dialog.className = 'app-dialog';
    dialog.setAttribute('aria-labelledby', 'app-dialog-title');
    const form = document.createElement('form');
    form.method = 'dialog';
    const heading = document.createElement('h2');
    heading.id = 'app-dialog-title';
    heading.textContent = title;
    const description = document.createElement('p');
    description.textContent = message;
    form.append(heading, description);
    let field;
    if (input) {
      field = document.createElement('input');
      field.className = 'text-input';
      field.type = secret ? 'password' : 'text';
      field.autocomplete = secret ? 'new-password' : 'off';
      field.value = initialValue;
      field.setAttribute('aria-label', message);
      form.appendChild(field);
    }
    const actions = document.createElement('div');
    actions.className = 'app-dialog-actions';
    if (cancel) {
      const cancelButton = document.createElement('button');
      cancelButton.type = 'button';
      cancelButton.className = 'btn';
      cancelButton.textContent = 'Cancel';
      cancelButton.onclick = () => dialog.close('cancel');
      actions.appendChild(cancelButton);
    }
    const ok = document.createElement('button');
    ok.type = 'submit';
    ok.className = 'btn btn-primary';
    ok.textContent = confirmLabel;
    actions.appendChild(ok);
    form.appendChild(actions);
    dialog.appendChild(form);
    dialog.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') event.stopPropagation();
    });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      dialog.close('confirm');
    });
    dialog.addEventListener('close', () => {
      const accepted = dialog.returnValue === 'confirm';
      const value = input ? (accepted ? field.value : null) : accepted;
      dialog.remove();
      resolve(value);
    }, { once: true });
    document.body.appendChild(dialog);
    dialog.showModal();
    if (field) {
      field.focus();
      if (!secret) field.select();
    } else {
      ok.focus();
    }
  });
}

export const confirmDialog = (message, options) => showDialog(message, options);
export const promptDialog = (message, initialValue = '', options = {}) =>
  showDialog(message, { ...options, input: true, initialValue });
export const messageDialog = (message, options = {}) =>
  showDialog(message, { ...options, cancel: false });

export function formatRelativeTime(iso) {
  if (!iso) return 'Never';
  const dt = new Date(iso);
  const diffSec = Math.floor((Date.now() - dt.getTime()) / 1000);
  if (diffSec < 10) return 'Just now';
  if (diffSec < 60) return `${diffSec}s ago`;
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h ago`;
  return dt.toLocaleDateString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

export function debounce(fn, ms) {
  let timer = null;
  return (...args) => {
    clearTimeout(timer);
    timer = setTimeout(() => fn(...args), ms);
  };
}
