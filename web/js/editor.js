// Full Notion-Style Block Editor: 20+ Block Types, Rich Text, Slash Menu, [[ Mentions,
// Markdown Shortcuts, Selection Formatting Toolbar, Drag-Drop Reorder & Synced Blocks

import { dispatch, dispatchWithoutSaveFlush, uploadBlob } from './api.js';
import { renderDatabaseEmbed } from './database.js';
import { createSaveQueue } from './save-queue.mjs';
import { createDraftJournal } from './draft-journal.mjs';
import {
  state,
  escapeHtml,
  getPageEmoji,
  EMOJI_PALETTE,
  COVER_GRADIENTS,
  openPopover,
  closePopover,
  showToast,
  confirmDialog,
  promptDialog,
} from './state.js';

const saveQueues = new Map();
const saveStates = new Map();
let draftJournal = null;

export function configureEditorDrafts(instanceId) {
  draftJournal = createDraftJournal(localStorage, instanceId, crypto.randomUUID());
}

export function listEditorDrafts() {
  return draftJournal?.list() || [];
}

export function discardEditorDraft(key) {
  if (!draftJournal) throw new Error('Draft recovery is not initialized');
  draftJournal.remove(key);
}

export async function recoverEditorDraft(key) {
  await flushEditorSaves();
  const draft = listEditorDrafts().find((item) => item.key === key);
  if (!draft) throw new Error('This draft no longer exists');
  if (draft.error) throw new Error(draft.error);
  await dispatchWithoutSaveFlush(draft.command.cmd, draft.command.args);
  draftJournal.remove(draft.key);
}

export async function recoverEditorDrafts() {
  await flushEditorSaves();
  const drafts = listEditorDrafts();
  if (!drafts.length) return;
  const targets = new Set();
  for (const draft of drafts) {
    if (draft.error) throw new Error('Some drafts need review in Storage & Backups.');
    const target = `${draft.command.cmd}:${draft.command.args.page_id || draft.command.args.block_id}`;
    if (targets.has(target)) throw new Error('Multiple sessions have drafts for the same field. Review and recover them individually in Storage & Backups.');
    targets.add(target);
  }
  if (!await confirmDialog(`Recover ${drafts.length} pending edits? This replaces the matching current fields. Cancel keeps the drafts for review in Storage & Backups.`)) return;
  for (const draft of drafts) {
    await dispatchWithoutSaveFlush(draft.command.cmd, draft.command.args);
    draftJournal.remove(draft.key);
  }
}

function journalEdit(key, command) {
  try {
    draftJournal?.write(key, command);
  } catch (error) {
    showToast(`Draft recovery is unavailable: ${error.message}. Keep this window open until saved.`, 'error');
  }
}

function acknowledgeDraft(key, command) {
  try {
    draftJournal?.acknowledge(key, command);
  } catch (error) {
    showToast(`Saved, but the recovery draft could not be cleared: ${error.message}`, 'error');
  }
}

function getSaveQueue(key, save) {
  if (!saveQueues.has(key)) {
    saveQueues.set(key, createSaveQueue(save, (next) => {
      const previous = saveStates.get(key);
      saveStates.set(key, next);
      const indicator = document.getElementById('page-save-indicator');
      const states = [...saveStates.values()];
      if (indicator) {
        indicator.textContent = states.some((s) => s.error)
          ? 'Save failed — retry by leaving the page'
          : states.some((s) => s.pending) ? 'Saving…' : 'Saved locally';
      }
      if (next.error && next.error !== previous?.error) {
        showToast(`Save failed: ${next.error.message}. Your edit is still pending.`, 'error');
      }
    }));
  }
  return saveQueues.get(key);
}

export async function flushEditorSaves() {
  do {
    for (const queue of saveQueues.values()) await queue.flush();
  } while (hasPendingEditorSaves());
}

export function hasPendingEditorSaves() {
  return [...saveQueues.values()].some((queue) => queue.hasPending());
}

let draggedBlockId = null;
let slashState = null; // { blockId, el, filter, selectedIdx, afterBlockId, parentBlockId }
let mentionState = null; // { blockId, el, filter, selectedIdx }

export const SLASH_ITEMS = [
  { cat: 'Basic Blocks', type: 'paragraph', icon: '¶', title: 'Text', desc: 'Plain paragraph text' },
  { cat: 'Basic Blocks', type: 'heading_1', icon: 'H1', title: 'Heading 1', desc: 'Large section heading' },
  { cat: 'Basic Blocks', type: 'heading_2', icon: 'H2', title: 'Heading 2', desc: 'Medium section heading' },
  { cat: 'Basic Blocks', type: 'heading_3', icon: 'H3', title: 'Heading 3', desc: 'Small subsection heading' },
  { cat: 'Basic Blocks', type: 'todo', icon: '☑', title: 'To-do list', desc: 'Track tasks with checkboxes' },
  { cat: 'Basic Blocks', type: 'bulleted_list', icon: '•', title: 'Bulleted list', desc: 'Simple bulleted list item' },
  { cat: 'Basic Blocks', type: 'numbered_list', icon: '1.', title: 'Numbered list', desc: 'Auto-numbered list item' },
  { cat: 'Basic Blocks', type: 'toggle', icon: '▸', title: 'Toggle list', desc: 'Collapsible nested content' },
  { cat: 'Basic Blocks', type: 'quote', icon: '❝', title: 'Quote', desc: 'Capture a pull quote' },
  { cat: 'Basic Blocks', type: 'callout', icon: '💡', title: 'Callout', desc: 'Highlighted notice box with icon' },
  { cat: 'Basic Blocks', type: 'divider', icon: '―', title: 'Divider', desc: 'Visual horizontal rule' },
  { cat: 'Data & Media', type: 'child_database', icon: '🗃️', title: 'Database — Inline', desc: 'Full 5-view Table / Kanban / Calendar DB' },
  { cat: 'Data & Media', type: 'table', icon: '⊞', title: 'Simple Table', desc: 'Lightweight editable rows & columns' },
  { cat: 'Data & Media', type: 'code', icon: '</>', title: 'Code Block', desc: 'Monospace snippet with language & copy' },
  { cat: 'Data & Media', type: 'equation', icon: '∑', title: 'Block Equation', desc: 'Mathematical formula block' },
  { cat: 'Data & Media', type: 'image', icon: '🖼', title: 'Image', desc: 'Embed URL or upload local image blob' },
  { cat: 'Data & Media', type: 'bookmark', icon: '🔖', title: 'Web Bookmark', desc: 'Rich link card with description' },
  { cat: 'Advanced', type: 'synced_block', icon: '🔄', title: 'Synced Block', desc: 'Edit once, stay synced across pages' },
  { cat: 'Advanced', type: 'column_list', icon: '▥', title: '2 Columns', desc: 'Side-by-side multi-column layout' },
  { cat: 'Advanced', type: 'table_of_contents', icon: '☰', title: 'Table of Contents', desc: 'Auto-outline linking page headings' },
  { cat: 'Advanced', type: 'child_page', icon: '📄', title: 'Sub-page', desc: 'Create a nested page inside this page' },
];

export function renderPageBundle(bundle, callbacks) {
  const { page, blocks, synced_sources, breadcrumbs, backlinks, comments, word_count } = bundle;
  const locked = Boolean(page.style?.locked);

  // Topbar Breadcrumbs
  const bcEl = document.getElementById('breadcrumbs');
  bcEl.innerHTML = '';
  breadcrumbs.forEach((b, idx) => {
    if (idx > 0) {
      const sep = document.createElement('span');
      sep.className = 'crumb-sep';
      sep.textContent = '/';
      bcEl.appendChild(sep);
    }
    const btn = document.createElement('button');
    btn.className = `crumb-btn ${idx === breadcrumbs.length - 1 ? 'current' : ''}`;
    btn.innerHTML = `<span>${escapeHtml(getPageEmoji(b.icon))}</span><span>${escapeHtml(b.title || 'Untitled')}</span>`;
    btn.onclick = () => callbacks.selectPage(b.id);
    bcEl.appendChild(btn);
  });

  // Topbar Favorite & Comments badges
  const favBtn = document.getElementById('btn-favorite-page');
  favBtn.textContent = page.is_favorite ? '★' : '☆';
  favBtn.classList.toggle('active', Boolean(page.is_favorite));

  const unresolvedComments = (comments || []).filter((c) => !c.resolved).length;
  const cBadge = document.getElementById('comments-count-badge');
  if (unresolvedComments > 0) {
    cBadge.textContent = String(unresolvedComments);
    cBadge.classList.remove('hidden');
  } else {
    cBadge.classList.add('hidden');
  }

  // Page Cover
  const coverEl = document.getElementById('page-cover-container');
  if (page.cover) {
    coverEl.classList.remove('hidden');
    if (page.cover.kind === 'gradient') {
      coverEl.style.background = page.cover.css;
    } else if (page.cover.kind === 'external') {
      coverEl.style.background = `url("${page.cover.url}") center / cover no-repeat`;
    } else if (page.cover.kind === 'blob') {
      coverEl.style.background = `url("/api/v1/blob/${page.cover.blob_id}") center / cover no-repeat`;
    }
    coverEl.innerHTML = `
      <div class="cover-hover-actions">
        <button class="cover-action-btn" id="btn-change-cover">Change cover</button>
        <button class="cover-action-btn" id="btn-remove-cover">Remove</button>
      </div>
    `;
    coverEl.querySelector('#btn-change-cover').onclick = (e) => openCoverPicker(e.currentTarget, page, callbacks);
    coverEl.querySelector('#btn-remove-cover').onclick = async () => {
      await dispatch('update_page', { page_id: page.id, patch: { cover: null } });
      await callbacks.reloadCurrentPage();
    };
  } else {
    coverEl.classList.add('hidden');
    coverEl.innerHTML = '';
  }

  // Canvas Styles
  const canvas = document.getElementById('page-canvas');
  canvas.className = 'page-canvas';
  if (page.style?.full_width) canvas.classList.add('full-width');
  if (page.style?.small_text) canvas.classList.add('small-text');
  if (page.style?.font === 'serif') canvas.classList.add('font-serif');
  if (page.style?.font === 'mono') canvas.classList.add('font-mono');

  document.getElementById('page-locked-pill').classList.toggle('hidden', !locked);
  document.getElementById('btn-add-icon').classList.toggle('hidden', Boolean(page.icon) || locked);
  document.getElementById('btn-add-cover').classList.toggle('hidden', Boolean(page.cover) || locked);

  // Page Icon
  const iconBtn = document.getElementById('page-icon-btn');
  if (page.icon) {
    iconBtn.classList.remove('hidden');
    iconBtn.textContent = getPageEmoji(page.icon);
    iconBtn.onclick = (e) => !locked && openEmojiPicker(e.currentTarget, async (emoji) => {
      await dispatch('update_page', {
        page_id: page.id,
        patch: { icon: emoji ? { kind: 'emoji', emoji } : null },
      });
      await callbacks.refreshWorkspace();
      await callbacks.reloadCurrentPage();
    });
  } else {
    iconBtn.classList.add('hidden');
  }

  document.getElementById('btn-add-icon').onclick = (e) => openEmojiPicker(e.currentTarget, async (emoji) => {
    await dispatch('update_page', {
      page_id: page.id,
      patch: { icon: emoji ? { kind: 'emoji', emoji } : null },
    });
    await callbacks.refreshWorkspace();
    await callbacks.reloadCurrentPage();
  });
  document.getElementById('btn-add-cover').onclick = (e) => openCoverPicker(e.currentTarget, page, callbacks);

  // Page Title
  const titleEl = document.getElementById('page-title-input');
  titleEl.contentEditable = locked ? 'false' : 'true';
  if (document.activeElement !== titleEl) {
    titleEl.textContent = page.title || '';
  }

  const updateCurrentBreadcrumbTitle = (nextTitle) => {
    page.title = nextTitle;
    document.title = `${nextTitle} — Notra`;
    const crumbText = document.querySelector('#breadcrumbs .crumb-btn.current span:last-child');
    if (crumbText) {
      crumbText.textContent = nextTitle;
    }
  };

  const titleQueue = getSaveQueue(`page:${page.id}`, async (nextTitle) => {
    const args = { page_id: page.id, patch: { title: nextTitle } };
    await dispatchWithoutSaveFlush('update_page', args);
    acknowledgeDraft(`page:${page.id}`, { cmd: 'update_page', args });
    callbacks.refreshWorkspace().catch((err) => showToast(err.message, 'error'));
    callbacks.refreshSyncStatus?.();
  });
  titleEl.oninput = () => {
    const nextTitle = titleEl.textContent.trim() || 'Untitled';
    updateCurrentBreadcrumbTitle(nextTitle);
    journalEdit(`page:${page.id}`, { cmd: 'update_page', args: { page_id: page.id, patch: { title: nextTitle } } });
    titleQueue.enqueue(nextTitle);
  };
  titleEl.onblur = () => {
    titleQueue.flush().catch(() => {});
  };
  titleEl.onkeydown = async (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      await titleQueue.flush();
      if (blocks.length > 0) {
        focusBlock(blocks[0].id, false);
      } else {
        const b = await dispatch('create_block', {
          page_id: page.id,
          parent_block_id: null,
          after_block_id: null,
          before_block_id: null,
          content: { type: 'paragraph', rich_text: [], color: 'default' },
        });
        await callbacks.reloadCurrentPage(b.id);
      }
    }
  };
  document.title = `${page.title || 'Untitled'} — Notra`;

  // Render Blocks Tree
  const container = document.getElementById('blocks-container');
  renderBlocksInto(container, page, blocks, synced_sources || {}, locked, callbacks);

  // Tail click appends empty paragraph
  document.getElementById('editor-tail-click').onclick = async () => {
    if (locked) return;
    const topBlocks = blocks.filter((b) => !b.parent_block_id);
    const last = topBlocks[topBlocks.length - 1];
    if (last && last.content.type === 'paragraph' && spansToPlain(last.content.rich_text).trim() === '') {
      focusBlock(last.id, true);
      return;
    }
    const b = await dispatch('create_block', {
      page_id: page.id,
      parent_block_id: null,
      after_block_id: last ? last.id : null,
      before_block_id: null,
      content: { type: 'paragraph', rich_text: [], color: 'default' },
    });
    await callbacks.reloadCurrentPage(b.id);
  };

  // Backlinks section
  const blSec = document.getElementById('backlinks-section');
  const blList = document.getElementById('backlinks-list');
  if (backlinks && backlinks.length > 0 && page.style?.show_backlinks !== false) {
    blSec.classList.remove('hidden');
    document.getElementById('backlinks-label').textContent = `${backlinks.length} Backlink${backlinks.length === 1 ? '' : 's'}`;
    blList.innerHTML = '';
    for (const bl of backlinks) {
      const card = document.createElement('div');
      card.className = 'backlink-card';
      card.innerHTML = `
        <div class="backlink-card-title">${escapeHtml(getPageEmoji(bl.source_page_icon))} ${escapeHtml(bl.source_page_title)}</div>
        <div class="backlink-card-snippet">${escapeHtml(bl.snippet || '')}</div>
      `;
      card.onclick = () => callbacks.selectPage(bl.source_page_id);
      blList.appendChild(card);
    }
  } else {
    blSec.classList.add('hidden');
  }

  // Stats
  document.getElementById('page-word-count').textContent = `${word_count || 0} words`;
  document.getElementById('page-read-time').textContent = `${Math.max(1, Math.ceil((word_count || 0) / 220))} min read`;
}

export function renderBlocksInto(container, page, blocks, syncedSources, locked, callbacks, parentId = null) {
  container.innerHTML = '';
  const byParent = new Map();
  for (const b of blocks) {
    const key = b.parent_block_id || '__root__';
    if (!byParent.has(key)) byParent.set(key, []);
    byParent.get(key).push(b);
  }
  for (const list of byParent.values()) {
    list.sort((a, b) => a.position.localeCompare(b.position));
  }

  const headings = blocks.filter((b) =>
    b.content.type === 'heading_1' || b.content.type === 'heading_2' || b.content.type === 'heading_3'
  );

  function renderLevel(pKey, mountEl) {
    const list = byParent.get(pKey) || [];
    let numCounter = 0;
    for (let i = 0; i < list.length; i++) {
      const block = list[i];
      if (block.content.type === 'numbered_list') numCounter++;
      else numCounter = 0;
      const el = buildBlockElement(block, page, list, i, numCounter, byParent, headings, syncedSources, locked, callbacks, renderLevel);
      mountEl.appendChild(el);
    }
  }

  renderLevel(parentId || '__root__', container);
}

function buildBlockElement(block, page, siblings, idx, numCounter, byParent, headings, syncedSources, locked, callbacks, renderLevel) {
  const wrapper = document.createElement('div');
  wrapper.className = 'block-wrapper';
  wrapper.dataset.blockId = block.id;

  const row = document.createElement('div');
  row.className = 'block-row';
  const color = block.content.color;
  if (color && color.endsWith('_bg') && block.content.type !== 'callout') {
    row.classList.add(`bg-${color}`);
  }

  // Gutter Controls (+ and ⋮⋮ drag handle)
  if (!locked) {
    const gutter = document.createElement('div');
    gutter.className = 'block-gutter';
    gutter.innerHTML = `
      <button class="gutter-btn add-btn" title="Add block below">+</button>
      <button class="gutter-btn drag-handle" draggable="true" title="Drag to move · Click for menu">⋮⋮</button>
    `;
    gutter.querySelector('.add-btn').onclick = (e) => {
      e.stopPropagation();
      openSlashMenuForNewBlock(e.currentTarget, page.id, block.parent_block_id, block.id, callbacks);
    };
    const handle = gutter.querySelector('.drag-handle');
    handle.onclick = (e) => {
      e.stopPropagation();
      openBlockActionMenu(e.currentTarget, block, page, callbacks);
    };
    handle.addEventListener('dragstart', (e) => {
      draggedBlockId = block.id;
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', block.id);
    });
    row.appendChild(gutter);

    // Drop target on wrapper
    wrapper.addEventListener('dragover', (e) => {
      if (!draggedBlockId || draggedBlockId === block.id) return;
      e.preventDefault();
      const rect = wrapper.getBoundingClientRect();
      const topHalf = e.clientY < rect.top + rect.height / 2;
      wrapper.classList.toggle('drop-before', topHalf);
      wrapper.classList.toggle('drop-after', !topHalf);
    });
    wrapper.addEventListener('dragleave', () => {
      wrapper.classList.remove('drop-before', 'drop-after');
    });
    wrapper.addEventListener('drop', async (e) => {
      e.preventDefault();
      const isBefore = wrapper.classList.contains('drop-before');
      wrapper.classList.remove('drop-before', 'drop-after');
      if (!draggedBlockId || draggedBlockId === block.id) return;
      const srcId = draggedBlockId;
      draggedBlockId = null;
      await dispatch('move_block', {
        block_id: srcId,
        target_page_id: page.id,
        target_parent_block_id: block.parent_block_id,
        after_block_id: isBefore ? null : block.id,
        before_block_id: isBefore ? block.id : null,
      });
      await callbacks.reloadCurrentPage();
    });
  }

  const body = document.createElement('div');
  body.className = 'block-body';
  const c = block.content;

  const blockQueue = getSaveQueue(`block:${block.id}`, async (nextContent) => {
    const args = { block_id: block.id, patch: { content: nextContent } };
    await dispatchWithoutSaveFlush('update_block', args);
    acknowledgeDraft(`block:${block.id}`, { cmd: 'update_block', args });
    callbacks.refreshSyncStatus?.();
  });
  const saveContent = (nextContent) => {
    Object.assign(c, nextContent);
    block.content = c;
    journalEdit(`block:${block.id}`, { cmd: 'update_block', args: { block_id: block.id, patch: { content: nextContent } } });
    blockQueue.enqueue(nextContent);
  };

  if (
    c.type === 'paragraph' ||
    c.type === 'heading_1' ||
    c.type === 'heading_2' ||
    c.type === 'heading_3' ||
    c.type === 'bulleted_list' ||
    c.type === 'numbered_list' ||
    c.type === 'todo' ||
    c.type === 'toggle' ||
    c.type === 'quote' ||
    c.type === 'callout'
  ) {
    const editable = createRichTextEditable(block, page, siblings, idx, locked, saveContent, callbacks);

    if (c.type === 'heading_1') {
      body.classList.add('block-h1');
      body.appendChild(editable);
    } else if (c.type === 'heading_2') {
      body.classList.add('block-h2');
      body.appendChild(editable);
    } else if (c.type === 'heading_3') {
      body.classList.add('block-h3');
      body.appendChild(editable);
    } else if (c.type === 'bulleted_list') {
      const line = document.createElement('div');
      line.className = 'list-line';
      line.innerHTML = `<span class="list-marker">•</span>`;
      line.appendChild(editable);
      body.appendChild(line);
    } else if (c.type === 'numbered_list') {
      const line = document.createElement('div');
      line.className = 'list-line';
      line.innerHTML = `<span class="list-marker">${numCounter}.</span>`;
      line.appendChild(editable);
      body.appendChild(line);
    } else if (c.type === 'todo') {
      const line = document.createElement('div');
      line.className = `list-line ${c.checked ? 'todo-checked' : ''}`;
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.className = 'todo-checkbox';
      cb.checked = Boolean(c.checked);
      cb.disabled = locked;
      cb.onchange = async () => {
        c.checked = cb.checked;
        line.classList.toggle('todo-checked', cb.checked);
        await dispatch('update_block', { block_id: block.id, patch: { content: c } });
        callbacks.refreshSyncStatus?.();
      };
      line.append(cb, editable);
      body.appendChild(line);
    } else if (c.type === 'toggle') {
      const line = document.createElement('div');
      line.className = 'toggle-line';
      const btn = document.createElement('button');
      btn.className = `toggle-btn ${c.collapsed ? '' : 'open'}`;
      btn.textContent = '▸';
      btn.onclick = async () => {
        c.collapsed = !c.collapsed;
        await dispatch('update_block', { block_id: block.id, patch: { content: c } });
        await callbacks.reloadCurrentPage();
      };
      line.append(btn, editable);
      body.appendChild(line);
    } else if (c.type === 'quote') {
      const q = document.createElement('blockquote');
      q.className = 'block-quote';
      q.appendChild(editable);
      body.appendChild(q);
    } else if (c.type === 'callout') {
      const box = document.createElement('div');
      box.className = `block-callout bg-${c.color || 'gray_bg'}`;
      const icBtn = document.createElement('button');
      icBtn.className = 'callout-icon-btn';
      icBtn.textContent = c.icon || '💡';
      icBtn.onclick = (e) => !locked && openEmojiPicker(e.currentTarget, async (emoji) => {
        c.icon = emoji || '💡';
        await dispatch('update_block', { block_id: block.id, patch: { content: c } });
        await callbacks.reloadCurrentPage();
      });
      box.append(icBtn, editable);
      body.appendChild(box);
    } else {
      body.appendChild(editable);
    }
  } else if (c.type === 'code') {
    const codeWrap = document.createElement('div');
    codeWrap.className = 'block-code';
    const langs = ['rust', 'typescript', 'javascript', 'sql', 'python', 'swift', 'kotlin', 'json', 'bash', 'html', 'css', 'plain'];
    codeWrap.innerHTML = `
      <div class="code-header">
        <select class="code-lang-select" ${locked ? 'disabled' : ''}>
          ${langs.map((l) => `<option value="${l}" ${c.language === l ? 'selected' : ''}>${l}</option>`).join('')}
        </select>
        <button class="ghost-btn copy-code-btn">Copy</button>
      </div>
    `;
    const ta = document.createElement('textarea');
    ta.className = 'code-editor';
    ta.dataset.blockInputId = block.id;
    ta.value = spansToPlain(c.rich_text);
    ta.readOnly = locked;
    ta.spellcheck = false;
    const autoSize = () => {
      ta.style.height = 'auto';
      ta.style.height = `${Math.max(54, ta.scrollHeight)}px`;
    };
    setTimeout(autoSize, 0);
    ta.oninput = () => {
      autoSize();
      saveContent({ ...c, rich_text: [{ text: ta.value, annotations: {} }] });
    };
    codeWrap.querySelector('.code-lang-select').onchange = (e) => {
      saveContent({ ...c, language: e.target.value });
    };
    codeWrap.querySelector('.copy-code-btn').onclick = () => {
      navigator.clipboard?.writeText(ta.value);
      showToast('Code copied to clipboard');
    };
    codeWrap.appendChild(ta);
    body.appendChild(codeWrap);
  } else if (c.type === 'divider') {
    body.innerHTML = `<hr class="block-divider" />`;
  } else if (c.type === 'equation') {
    const eq = document.createElement('div');
    eq.className = 'block-equation';
    eq.textContent = c.expression || 'E = mc^2';
    eq.title = 'Click to edit equation';
    eq.onclick = async () => {
      if (locked) return;
      const next = await promptDialog('Edit block equation (LaTeX/Math expression):', c.expression || '');
      if (next === null) return;
      await dispatch('update_block', { block_id: block.id, patch: { content: { type: 'equation', expression: next } } });
      await callbacks.reloadCurrentPage();
    };
    body.appendChild(eq);
  } else if (c.type === 'image') {
    const fig = document.createElement('figure');
    fig.className = 'block-image';
    fig.innerHTML = `
      <img src="${escapeHtml(c.url)}" alt="${escapeHtml(spansToPlain(c.caption))}" />
      <figcaption class="block-image-caption">${escapeHtml(spansToPlain(c.caption) || '')}</figcaption>
    `;
    body.appendChild(fig);
  } else if (c.type === 'bookmark') {
    const a = document.createElement('a');
    a.className = 'block-bookmark';
    a.href = c.url;
    a.target = '_blank';
    a.rel = 'noopener noreferrer';
    a.innerHTML = `
      <div class="bookmark-title">🔖 ${escapeHtml(c.title || c.url)}</div>
      ${c.description ? `<div class="bookmark-desc">${escapeHtml(c.description)}</div>` : ''}
      <div class="bookmark-url">${escapeHtml(c.url)}</div>
    `;
    body.appendChild(a);
  } else if (c.type === 'table') {
    body.appendChild(buildSimpleTableBlock(block, c.data, locked, callbacks, saveContent));
  } else if (c.type === 'table_of_contents') {
    const toc = document.createElement('div');
    toc.className = 'block-toc';
    toc.innerHTML = `<div class="toc-title">Table of Contents</div>`;
    if (headings.length === 0) {
      toc.innerHTML += `<div style="font-size:12.5px;color:var(--text-muted);">Add Heading 1–3 blocks to populate outline.</div>`;
    } else {
      for (const h of headings) {
        const lvl = h.content.type === 'heading_1' ? 1 : h.content.type === 'heading_2' ? 2 : 3;
        const btn = document.createElement('button');
        btn.className = `toc-link lvl-${lvl}`;
        btn.textContent = spansToPlain(h.content.rich_text) || 'Untitled Heading';
        btn.onclick = () => {
          const target = document.querySelector(`[data-block-id="${h.id}"]`);
          target?.scrollIntoView({ behavior: 'smooth', block: 'center' });
        };
        toc.appendChild(btn);
      }
    }
    body.appendChild(toc);
  } else if (c.type === 'child_page') {
    const link = document.createElement('div');
    link.className = 'block-child-page';
    link.innerHTML = `<span>📄</span><span>${escapeHtml(c.title || 'Untitled')}</span>`;
    link.onclick = () => callbacks.selectPage(c.page_id);
    body.appendChild(link);
  } else if (c.type === 'child_database') {
    const dbSlot = document.createElement('div');
    body.appendChild(dbSlot);
    renderDatabaseEmbed(dbSlot, c.database_id, callbacks);
  } else if (c.type === 'synced_block') {
    const sb = document.createElement('div');
    sb.className = 'block-synced';
    const isMirror = Boolean(c.source_block_id);
    const sourceId = c.source_block_id || block.id;
    sb.innerHTML = `
      <div class="synced-badge-bar">
        <span>🔄 ${isMirror ? 'Synced from original block' : 'Synced Block (Original)'}</span>
        <div style="display:flex;gap:6px;">
          ${!isMirror ? `<button class="ghost-btn copy-sync-btn">Copy sync reference</button>` : ''}
        </div>
      </div>
      <div class="synced-inner"></div>
    `;
    const copyBtn = sb.querySelector('.copy-sync-btn');
    if (copyBtn) {
      copyBtn.onclick = () => {
        localStorage.setItem('notra_synced_block_clipboard', block.id);
        showToast('Synced Block ID copied! Use /synced on another page to mirror it.', 'success');
      };
    }
    const inner = sb.querySelector('.synced-inner');
    if (isMirror) {
      const mirrored = syncedSources[sourceId] || [];
      if (mirrored.length === 0) {
        inner.innerHTML = `<div style="font-size:12.5px;color:var(--text-muted);">Synced source block has no children yet.</div>`;
      } else {
        for (const mb of mirrored) {
          const preview = document.createElement('div');
          preview.style.cssText = 'padding:6px 10px;border-radius:6px;background:var(--tint-green-bg);font-size:13.5px;margin-bottom:4px;';
          preview.textContent = (mb.content.icon ? mb.content.icon + ' ' : '') + extractBlockPlainText(mb.content);
          inner.appendChild(preview);
        }
      }
    }
    body.appendChild(sb);
  } else if (c.type === 'column_list') {
    const cols = document.createElement('div');
    cols.className = 'block-columns';
    const childCols = byParent.get(block.id) || [];
    for (const colBlock of childCols) {
      const colDiv = document.createElement('div');
      colDiv.className = 'block-column';
      renderLevel(colBlock.id, colDiv);
      if (!locked) {
        const addColBtn = document.createElement('button');
        addColBtn.className = 'ghost-btn';
        addColBtn.textContent = '+ Add block';
        addColBtn.onclick = async () => {
          const b = await dispatch('create_block', {
            page_id: page.id,
            parent_block_id: colBlock.id,
            after_block_id: null,
            before_block_id: null,
            content: { type: 'paragraph', rich_text: [], color: 'default' },
          });
          await callbacks.reloadCurrentPage(b.id);
        };
        colDiv.appendChild(addColBtn);
      }
      cols.appendChild(colDiv);
    }
    body.appendChild(cols);
    row.appendChild(body);
    wrapper.appendChild(row);
    return wrapper;
  } else {
    body.textContent = extractBlockPlainText(c);
  }

  row.appendChild(body);
  wrapper.appendChild(row);

  // Nested children (for Toggle, Lists, SyncedBlock original, etc.)
  const childList = byParent.get(block.id) || [];
  const isCollapsedToggle = c.type === 'toggle' && c.collapsed;
  if (!isCollapsedToggle && (childList.length > 0 || c.type === 'toggle' || (c.type === 'synced_block' && !c.source_block_id))) {
    const childrenWrap = document.createElement('div');
    childrenWrap.className = 'block-children';
    if (c.type === 'synced_block' && !c.source_block_id) {
      const target = body.querySelector('.synced-inner');
      renderLevel(block.id, target);
    } else {
      renderLevel(block.id, childrenWrap);
      if (c.type === 'toggle' && !locked) {
        const addInside = document.createElement('button');
        addInside.className = 'ghost-btn';
        addInside.textContent = '+ Add inside toggle';
        addInside.onclick = async () => {
          const b = await dispatch('create_block', {
            page_id: page.id,
            parent_block_id: block.id,
            after_block_id: childList[childList.length - 1]?.id || null,
            before_block_id: null,
            content: { type: 'paragraph', rich_text: [], color: 'default' },
          });
          await callbacks.reloadCurrentPage(b.id);
        };
        childrenWrap.appendChild(addInside);
      }
      wrapper.appendChild(childrenWrap);
    }
  }

  return wrapper;
}

function createRichTextEditable(block, page, siblings, idx, locked, saveContent, callbacks) {
  const el = document.createElement('div');
  el.className = 'editable-text';
  el.contentEditable = locked ? 'false' : 'true';
  el.dataset.blockInputId = block.id;
  el.dataset.placeholder = placeholderFor(block.content.type);
  el.innerHTML = spansToHtml(block.content.rich_text || []);

  // Click inline page mentions to navigate!
  el.addEventListener('click', (e) => {
    const mention = e.target.closest('.inline-mention');
    if (mention && mention.dataset.pageId) {
      e.preventDefault();
      callbacks.selectPage(mention.dataset.pageId);
    }
  });

  el.addEventListener('input', async () => {
    const text = el.textContent || '';

    // Markdown shortcut auto-conversion!
    if (block.content.type === 'paragraph') {
      const converted = detectMarkdownShortcut(text);
      if (converted) {
        await dispatch('update_block', { block_id: block.id, patch: { content: converted } });
        await callbacks.reloadCurrentPage(block.id);
        return;
      }
    }

    // Slash menu trigger
    if (text.startsWith('/')) {
      openSlashMenuInline(block.id, el, text.slice(1), page.id, block.parent_block_id, callbacks);
    } else if (slashState && slashState.blockId === block.id) {
      closeSlashMenu();
    }

    // Page Mention `[[` trigger
    const bracketIdx = text.lastIndexOf('[[');
    if (bracketIdx !== -1 && !text.slice(bracketIdx).includes(']]')) {
      openMentionMenu(block.id, el, text.slice(bracketIdx + 2), saveContent, block);
    } else if (mentionState && mentionState.blockId === block.id) {
      closeMentionMenu();
    }

    const spans = htmlToSpans(el);
    saveContent({ ...block.content, rich_text: spans });
  });

  el.addEventListener('keydown', async (e) => {
    // Handle Slash Menu keyboard navigation
    if (slashState && slashState.blockId === block.id) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === 'Escape') {
        e.preventDefault();
        handleSlashKey(e.key, callbacks);
        return;
      }
    }
    // Handle Mention Menu keyboard navigation
    if (mentionState && mentionState.blockId === block.id) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === 'Escape') {
        e.preventDefault();
        handleMentionKey(e.key, callbacks);
        return;
      }
    }

    // Enter creates new block right below
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      // Persist current edits immediately before creating sibling
      await dispatch('update_block', {
        block_id: block.id,
        patch: { content: { ...block.content, rich_text: htmlToSpans(el) } },
      });
      const nextType =
        block.content.type === 'bulleted_list' ||
        block.content.type === 'numbered_list' ||
        block.content.type === 'todo'
          ? block.content.type
          : 'paragraph';
      const nextContent =
        nextType === 'todo'
          ? { type: 'todo', rich_text: [], checked: false, color: 'default' }
          : { type: nextType, rich_text: [], color: 'default' };
      const created = await dispatch('create_block', {
        page_id: page.id,
        parent_block_id: block.parent_block_id,
        after_block_id: block.id,
        before_block_id: null,
        content: nextContent,
      });
      await callbacks.reloadCurrentPage(created.id);
      return;
    }

    // Backspace on empty block -> revert to paragraph or delete block
    if (e.key === 'Backspace' && (el.textContent || '').trim() === '') {
      e.preventDefault();
      if (block.content.type !== 'paragraph') {
        await dispatch('update_block', {
          block_id: block.id,
          patch: { content: { type: 'paragraph', rich_text: [], color: 'default' } },
        });
        await callbacks.reloadCurrentPage(block.id);
      } else if (siblings.length > 1 || block.parent_block_id) {
        const prevBlock = siblings[idx - 1];
        await dispatch('delete_block', { block_id: block.id });
        await callbacks.reloadCurrentPage(prevBlock ? prevBlock.id : null);
      }
      return;
    }

    // Tab / Shift+Tab indents or outdents block!
    if (e.key === 'Tab') {
      e.preventDefault();
      if (!e.shiftKey && idx > 0) {
        const prevSibling = siblings[idx - 1];
        await dispatch('move_block', {
          block_id: block.id,
          target_page_id: page.id,
          target_parent_block_id: prevSibling.id,
          after_block_id: null,
          before_block_id: null,
        });
        await callbacks.reloadCurrentPage(block.id);
      } else if (e.shiftKey && block.parent_block_id) {
        await dispatch('move_block', {
          block_id: block.id,
          target_page_id: page.id,
          target_parent_block_id: null,
          after_block_id: block.parent_block_id,
          before_block_id: null,
        });
        await callbacks.reloadCurrentPage(block.id);
      }
      return;
    }

    // ArrowUp / ArrowDown focus jump across blocks
    if (e.key === 'ArrowUp' && idx > 0) {
      const sel = window.getSelection();
      if (sel && sel.anchorOffset === 0) {
        e.preventDefault();
        focusBlock(siblings[idx - 1].id, true);
      }
    } else if (e.key === 'ArrowDown' && idx < siblings.length - 1) {
      const sel = window.getSelection();
      if (sel && sel.anchorOffset >= (el.textContent || '').length) {
        e.preventDefault();
        focusBlock(siblings[idx + 1].id, false);
      }
    }
  });

  return el;
}

function detectMarkdownShortcut(text) {
  if (text === '# ') return { type: 'heading_1', rich_text: [], color: 'default', is_toggleable: false, collapsed: false };
  if (text === '## ') return { type: 'heading_2', rich_text: [], color: 'default', is_toggleable: false, collapsed: false };
  if (text === '### ') return { type: 'heading_3', rich_text: [], color: 'default', is_toggleable: false, collapsed: false };
  if (text === '- ' || text === '* ') return { type: 'bulleted_list', rich_text: [], color: 'default' };
  if (text === '1. ') return { type: 'numbered_list', rich_text: [], color: 'default' };
  if (text === '[] ' || text === '[ ] ') return { type: 'todo', rich_text: [], checked: false, color: 'default' };
  if (text === '> ') return { type: 'quote', rich_text: [], color: 'default' };
  if (text === '---') return { type: 'divider' };
  if (text === '```') return { type: 'code', rich_text: [], language: 'rust', caption: [] };
  return null;
}

function placeholderFor(t) {
  const m = {
    paragraph: "Type '/' for commands, '[[' to link a page…",
    heading_1: 'Heading 1',
    heading_2: 'Heading 2',
    heading_3: 'Heading 3',
    bulleted_list: 'List item',
    numbered_list: 'List item',
    todo: 'To-do',
    toggle: 'Toggle heading',
    quote: 'Empty quote',
    callout: 'Callout text…',
  };
  return m[t] || '';
}

function buildSimpleTableBlock(block, data, locked, callbacks, saveContent) {
  const wrap = document.createElement('div');
  wrap.className = 'block-table-wrap';
  const table = document.createElement('table');
  table.className = 'block-table';

  const persistTable = () => saveContent({ type: 'table', data });

  data.rows.forEach((rowCells, rIdx) => {
    const tr = document.createElement('tr');
    rowCells.forEach((cellSpans, cIdx) => {
      const cellEl = document.createElement(rIdx === 0 && data.has_column_header ? 'th' : 'td');
      cellEl.contentEditable = locked ? 'false' : 'true';
      cellEl.innerHTML = spansToHtml(cellSpans);
      cellEl.oninput = () => {
        data.rows[rIdx][cIdx] = htmlToSpans(cellEl);
        persistTable();
      };
      tr.appendChild(cellEl);
    });
    table.appendChild(tr);
  });
  wrap.appendChild(table);

  if (!locked) {
    const ctrls = document.createElement('div');
    ctrls.className = 'table-controls';
    ctrls.innerHTML = `
      <button class="ghost-btn" data-t="add-row">+ Row</button>
      <button class="ghost-btn" data-t="add-col">+ Column</button>
    `;
    ctrls.querySelector('[data-t="add-row"]').onclick = async () => {
      const cols = data.rows[0]?.length || 3;
      data.rows.push(Array.from({ length: cols }, () => [{ text: '', annotations: {} }]));
      await dispatch('update_block', { block_id: block.id, patch: { content: { type: 'table', data } } });
      await callbacks.reloadCurrentPage();
    };
    ctrls.querySelector('[data-t="add-col"]').onclick = async () => {
      data.rows.forEach((r, idx) => r.push([{ text: idx === 0 ? `Col ${r.length + 1}` : '', annotations: {} }]));
      await dispatch('update_block', { block_id: block.id, patch: { content: { type: 'table', data } } });
      await callbacks.reloadCurrentPage();
    };
    wrap.appendChild(ctrls);
  }
  return wrap;
}

// =========================================================================
// SLASH COMMAND MENU
// =========================================================================
function openSlashMenuInline(blockId, anchorEl, filter, pageId, parentBlockId, callbacks) {
  slashState = { mode: 'replace', blockId, anchorEl, filter, selectedIdx: 0, pageId, parentBlockId };
  renderSlashMenu(callbacks);
}

function openSlashMenuForNewBlock(anchorEl, pageId, parentBlockId, afterBlockId, callbacks) {
  slashState = { mode: 'insert', blockId: null, anchorEl, filter: '', selectedIdx: 0, pageId, parentBlockId, afterBlockId };
  renderSlashMenu(callbacks);
}

function getFilteredSlashItems() {
  if (!slashState) return [];
  const q = slashState.filter.trim().toLowerCase();
  return SLASH_ITEMS.filter((it) =>
    !q || it.title.toLowerCase().includes(q) || it.type.includes(q) || it.desc.toLowerCase().includes(q)
  );
}

function renderSlashMenu(callbacks) {
  const menu = document.getElementById('slash-menu');
  const items = getFilteredSlashItems();
  if (!slashState || items.length === 0) {
    closeSlashMenu();
    return;
  }
  slashState.selectedIdx = Math.min(slashState.selectedIdx, items.length - 1);

  menu.innerHTML = '';
  let lastCat = null;
  items.forEach((it, idx) => {
    if (it.cat !== lastCat) {
      const hdr = document.createElement('div');
      hdr.className = 'menu-section-label';
      hdr.textContent = it.cat;
      menu.appendChild(hdr);
      lastCat = it.cat;
    }
    const btn = document.createElement('button');
    btn.className = `menu-item ${idx === slashState.selectedIdx ? 'selected' : ''}`;
    btn.innerHTML = `
      <span class="menu-item-icon">${escapeHtml(it.icon)}</span>
      <span class="menu-item-body">
        <div class="menu-item-title">${escapeHtml(it.title)}</div>
        <div class="menu-item-desc">${escapeHtml(it.desc)}</div>
      </span>
    `;
    btn.onmousedown = (e) => {
      e.preventDefault();
      executeSlashSelection(it.type, callbacks);
    };
    menu.appendChild(btn);
  });

  menu.classList.remove('hidden');
  const rect = slashState.anchorEl.getBoundingClientRect();
  const top = Math.min(rect.bottom + 6, window.innerHeight - 360);
  const left = Math.min(rect.left, window.innerWidth - 340);
  menu.style.left = `${Math.max(12, left)}px`;
  menu.style.top = `${Math.max(12, top)}px`;
}

function handleSlashKey(key, callbacks) {
  const items = getFilteredSlashItems();
  if (key === 'Escape') {
    closeSlashMenu();
  } else if (key === 'ArrowDown') {
    slashState.selectedIdx = (slashState.selectedIdx + 1) % items.length;
    renderSlashMenu(callbacks);
  } else if (key === 'ArrowUp') {
    slashState.selectedIdx = (slashState.selectedIdx - 1 + items.length) % items.length;
    renderSlashMenu(callbacks);
  } else if (key === 'Enter' && items[slashState.selectedIdx]) {
    executeSlashSelection(items[slashState.selectedIdx].type, callbacks);
  }
}

export function closeSlashMenu() {
  slashState = null;
  const menu = document.getElementById('slash-menu');
  menu.classList.add('hidden');
  menu.innerHTML = '';
}

async function executeSlashSelection(type, callbacks) {
  const st = slashState;
  closeSlashMenu();
  if (!st) return;

  const content = await buildNewBlockContent(type, st.pageId, callbacks);
  if (!content) return;

  let targetId = st.blockId;
  if (st.mode === 'replace' && st.blockId) {
    await dispatch('update_block', { block_id: st.blockId, patch: { content } });
  } else {
    const b = await dispatch('create_block', {
      page_id: st.pageId,
      parent_block_id: st.parentBlockId || null,
      after_block_id: st.afterBlockId || null,
      before_block_id: null,
      content,
    });
    targetId = b.id;
  }

  // If 2-Column Layout, automatically scaffold 2 Column children + 1 starter paragraph in each!
  if (type === 'column_list' && targetId) {
    for (let i = 0; i < 2; i++) {
      const col = await dispatch('create_block', {
        page_id: st.pageId,
        parent_block_id: targetId,
        after_block_id: null,
        before_block_id: null,
        content: { type: 'column', width_ratio: 0.5 },
      });
      await dispatch('create_block', {
        page_id: st.pageId,
        parent_block_id: col.id,
        after_block_id: null,
        before_block_id: null,
        content: { type: 'paragraph', rich_text: [{ text: `Column ${i + 1}`, annotations: {} }], color: 'default' },
      });
    }
  }

  await callbacks.refreshWorkspace();
  await callbacks.reloadCurrentPage(targetId);
}

async function buildNewBlockContent(type, pageId, callbacks) {
  const wsId = state.activeWorkspace.id;
  switch (type) {
    case 'paragraph': return { type: 'paragraph', rich_text: [], color: 'default' };
    case 'heading_1': return { type: 'heading_1', rich_text: [], color: 'default', is_toggleable: false, collapsed: false };
    case 'heading_2': return { type: 'heading_2', rich_text: [], color: 'default', is_toggleable: false, collapsed: false };
    case 'heading_3': return { type: 'heading_3', rich_text: [], color: 'default', is_toggleable: false, collapsed: false };
    case 'bulleted_list': return { type: 'bulleted_list', rich_text: [], color: 'default' };
    case 'numbered_list': return { type: 'numbered_list', rich_text: [], color: 'default' };
    case 'todo': return { type: 'todo', rich_text: [], checked: false, color: 'default' };
    case 'toggle': return { type: 'toggle', rich_text: [], collapsed: false, color: 'default' };
    case 'quote': return { type: 'quote', rich_text: [], color: 'default' };
    case 'callout': return { type: 'callout', rich_text: [], icon: '💡', color: 'gray_bg' };
    case 'code': return { type: 'code', rich_text: [], language: 'rust', caption: [] };
    case 'divider': return { type: 'divider' };
    case 'equation': return { type: 'equation', expression: 'f(x) = \\int_{-\\infty}^{\\infty} e^{-x^2} dx' };
    case 'table': return {
      type: 'table',
      data: {
        has_column_header: true,
        has_row_header: false,
        rows: [
          [[{ text: 'Column 1', annotations: { bold: true } }], [{ text: 'Column 2', annotations: { bold: true } }], [{ text: 'Column 3', annotations: { bold: true } }]],
          [[{ text: '', annotations: {} }], [{ text: '', annotations: {} }], [{ text: '', annotations: {} }]],
        ],
      },
    };
    case 'table_of_contents': return { type: 'table_of_contents', color: 'default' };
    case 'column_list': return { type: 'column_list' };
    case 'image': {
      const url = await promptDialog('Paste image URL (or leave blank to upload a file):');
      if (url === null) return null;
      if (url.trim()) {
        return { type: 'image', url: url.trim(), blob_id: null, caption: [], width_percent: null };
      }
      const uploaded = await promptLocalFileUpload(wsId, 'image/*');
      if (!uploaded) return null;
      return { type: 'image', url: uploaded.url, blob_id: uploaded.meta.id, caption: [{ text: uploaded.meta.filename, annotations: {} }], width_percent: null };
    }
    case 'bookmark': {
      const url = await promptDialog('Bookmark URL:', 'https://example.com');
      if (!url) return null;
      const title = await promptDialog('Bookmark Title (optional):', url) || url;
      return { type: 'bookmark', url, title, description: null, caption: [] };
    }
    case 'child_database': {
      const enteredTitle = await promptDialog('Database name:', 'Untitled Database');
      if (enteredTitle === null) return null;
      const title = enteredTitle || 'Untitled Database';
      const db = await dispatch('create_database', {
        workspace_id: wsId,
        page_id: pageId,
        title,
        icon: '🗃️',
        properties: null,
        views: null,
      });
      await dispatch('create_database_row', {
        database_id: db.id,
        properties: { title: { type: 'title', value: 'First Item' }, status: { type: 'status', value: 'Not started' } },
        icon: { kind: 'emoji', emoji: '📄' },
      });
      return { type: 'child_database', database_id: db.id, title: db.title };
    }
    case 'child_page': {
      const enteredTitle = await promptDialog('Sub-page title:', 'Untitled Subpage');
      if (enteredTitle === null) return null;
      const title = enteredTitle || 'Untitled Subpage';
      const child = await dispatch('create_page', {
        workspace_id: wsId,
        parent_id: pageId,
        title,
        icon: { kind: 'emoji', emoji: '📄' },
        cover: null,
        initial_blocks: null,
      });
      state.expandedPages.add(pageId);
      return { type: 'child_page', page_id: child.id, title: child.title };
    }
    case 'synced_block': {
      const clip = localStorage.getItem('notra_synced_block_clipboard');
      if (clip && await confirmDialog('Mirror the Synced Block you previously copied? (Cancel creates a new original Synced Block)')) {
        return { type: 'synced_block', source_block_id: clip };
      }
      return { type: 'synced_block', source_block_id: null };
    }
    default:
      return { type: 'paragraph', rich_text: [], color: 'default' };
  }
}

// =========================================================================
// PAGE MENTION MENU (`[[`) -> AUTOMATIC BACKLINKS!
// =========================================================================
function openMentionMenu(blockId, el, filter, saveContent, block) {
  mentionState = { blockId, el, filter: filter.toLowerCase(), selectedIdx: 0, saveContent, block };
  renderMentionMenu();
}

function getMentionCandidates() {
  if (!mentionState) return [];
  return state.allPages
    .filter((p) => !p.deleted_at && p.id !== state.currentPageId)
    .filter((p) => !mentionState.filter || (p.title || '').toLowerCase().includes(mentionState.filter))
    .slice(0, 8);
}

function renderMentionMenu() {
  const menu = document.getElementById('mention-menu');
  const pages = getMentionCandidates();
  if (!mentionState || pages.length === 0) {
    closeMentionMenu();
    return;
  }
  mentionState.selectedIdx = Math.min(mentionState.selectedIdx, pages.length - 1);
  menu.innerHTML = `<div class="menu-section-label">Link to Page (Creates Backlink)</div>`;
  pages.forEach((p, idx) => {
    const btn = document.createElement('button');
    btn.className = `menu-item ${idx === mentionState.selectedIdx ? 'selected' : ''}`;
    btn.innerHTML = `<span class="menu-item-icon">${escapeHtml(getPageEmoji(p.icon))}</span><span>${escapeHtml(p.title || 'Untitled')}</span>`;
    btn.onmousedown = (e) => {
      e.preventDefault();
      insertPageMention(p);
    };
    menu.appendChild(btn);
  });
  menu.classList.remove('hidden');
  const rect = mentionState.el.getBoundingClientRect();
  menu.style.left = `${Math.max(12, Math.min(rect.left, window.innerWidth - 280))}px`;
  menu.style.top = `${Math.max(12, Math.min(rect.bottom + 6, window.innerHeight - 280))}px`;
}

function handleMentionKey(key) {
  const pages = getMentionCandidates();
  if (key === 'Escape') closeMentionMenu();
  else if (key === 'ArrowDown') {
    mentionState.selectedIdx = (mentionState.selectedIdx + 1) % pages.length;
    renderMentionMenu();
  } else if (key === 'ArrowUp') {
    mentionState.selectedIdx = (mentionState.selectedIdx - 1 + pages.length) % pages.length;
    renderMentionMenu();
  } else if (key === 'Enter' && pages[mentionState.selectedIdx]) {
    insertPageMention(pages[mentionState.selectedIdx]);
  }
}

function insertPageMention(targetPage) {
  const st = mentionState;
  closeMentionMenu();
  if (!st) return;
  const el = st.el;
  const html = el.innerHTML;
  const idx = html.lastIndexOf('[[');
  const chip = `<span class="inline-mention" contenteditable="false" data-page-id="${escapeHtml(targetPage.id)}">📄 ${escapeHtml(targetPage.title || 'Untitled')}</span>&nbsp;`;
  el.innerHTML = idx !== -1 ? html.slice(0, idx) + chip : html + chip;
  const spans = htmlToSpans(el);
  st.saveContent({ ...st.block.content, rich_text: spans });
  showToast(`Linked to "${targetPage.title}"`);
}

export function closeMentionMenu() {
  mentionState = null;
  const m = document.getElementById('mention-menu');
  m.classList.add('hidden');
  m.innerHTML = '';
}

// =========================================================================
// BLOCK ACTION MENU (Turn Into, Colors, Duplicate, Comment, Delete)
// =========================================================================
function openBlockActionMenu(anchorEl, block, page, callbacks) {
  openPopover(anchorEl, (pop) => {
    const plain = extractBlockPlainText(block.content);
    pop.innerHTML = `
      <div class="menu-section-label">Turn Into</div>
      <div style="display:grid;grid-template-columns:1fr 1fr;gap:2px;padding:0 2px;">
        <button class="menu-item" data-turn="paragraph">¶ Text</button>
        <button class="menu-item" data-turn="heading_1">H1 Heading 1</button>
        <button class="menu-item" data-turn="heading_2">H2 Heading 2</button>
        <button class="menu-item" data-turn="todo">☑ To-do</button>
        <button class="menu-item" data-turn="bulleted_list">• Bullet</button>
        <button class="menu-item" data-turn="callout">💡 Callout</button>
        <button class="menu-item" data-turn="quote">❝ Quote</button>
        <button class="menu-item" data-turn="toggle">▸ Toggle</button>
      </div>
      <div class="menu-divider"></div>
      <div class="menu-section-label">Tint Background</div>
      <div style="display:flex;gap:4px;padding:4px 8px;flex-wrap:wrap;">
        ${['default', 'gray_bg', 'yellow_bg', 'green_bg', 'blue_bg', 'orange_bg', 'pink_bg', 'red_bg'].map((col) =>
          `<button class="btn btn-sm bg-${col}" data-col="${col}" style="width:24px;height:24px;padding:0;" title="${col}">A</button>`
        ).join('')}
      </div>
      <div class="menu-divider"></div>
      <button class="menu-item" data-act="dup"><span class="menu-item-icon">⧉</span><span>Duplicate block</span></button>
      <button class="menu-item" data-act="comment"><span class="menu-item-icon">💬</span><span>Comment on block</span></button>
      <button class="menu-item danger" data-act="del"><span class="menu-item-icon">⌫</span><span>Delete</span></button>
    `;

    pop.querySelectorAll('[data-turn]').forEach((btn) => {
      btn.onclick = async () => {
        const nextType = btn.dataset.turn;
        const rt = block.content.rich_text || [{ text: plain, annotations: {} }];
        let nextContent = { type: nextType, rich_text: rt, color: 'default' };
        if (nextType === 'todo') nextContent.checked = false;
        if (nextType === 'toggle') nextContent.collapsed = false;
        if (nextType === 'callout') { nextContent.icon = '💡'; nextContent.color = 'gray_bg'; }
        closePopover();
        await dispatch('update_block', { block_id: block.id, patch: { content: nextContent } });
        await callbacks.reloadCurrentPage(block.id);
      };
    });

    pop.querySelectorAll('[data-col]').forEach((btn) => {
      btn.onclick = async () => {
        closePopover();
        await dispatch('update_block', {
          block_id: block.id,
          patch: { content: { ...block.content, color: btn.dataset.col } },
        });
        await callbacks.reloadCurrentPage();
      };
    });

    pop.querySelector('[data-act="dup"]').onclick = async () => {
      closePopover();
      await dispatch('duplicate_block', { block_id: block.id });
      await callbacks.reloadCurrentPage();
    };
    pop.querySelector('[data-act="comment"]').onclick = () => {
      closePopover();
      callbacks.openCommentsDrawer(block.id);
    };
    pop.querySelector('[data-act="del"]').onclick = async () => {
      closePopover();
      await dispatch('delete_block', { block_id: block.id });
      await callbacks.reloadCurrentPage();
    };
  });
}

// =========================================================================
// FLOATING SELECTION FORMATTING TOOLBAR
// =========================================================================
export function setupSelectionToolbar() {
  const bar = document.getElementById('selection-toolbar');

  document.addEventListener('selectionchange', () => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || !sel.rangeCount) {
      bar.classList.add('hidden');
      return;
    }
    const anchorEl = sel.anchorNode?.nodeType === 3 ? sel.anchorNode.parentElement : sel.anchorNode;
    const editable = anchorEl?.closest?.('.editable-text');
    if (!editable) {
      bar.classList.add('hidden');
      return;
    }
    const rect = sel.getRangeAt(0).getBoundingClientRect();
    if (!rect.width) {
      bar.classList.add('hidden');
      return;
    }
    bar.classList.remove('hidden');
    bar.style.left = `${Math.max(12, rect.left + rect.width / 2 - bar.offsetWidth / 2)}px`;
    bar.style.top = `${Math.max(10, rect.top - 42)}px`;
  });

  bar.addEventListener('mousedown', async (e) => {
    e.preventDefault();
    const btn = e.target.closest('button[data-fmt]');
    if (!btn) return;
    const fmt = btn.dataset.fmt;
    if (fmt === 'bold') document.execCommand('bold');
    else if (fmt === 'italic') document.execCommand('italic');
    else if (fmt === 'underline') document.execCommand('underline');
    else if (fmt === 'strikethrough') document.execCommand('strikeThrough');
    else if (fmt === 'code') {
      const text = window.getSelection().toString();
      document.execCommand('insertHTML', false, `<code>${escapeHtml(text)}</code>`);
    } else if (fmt === 'highlight') {
      document.execCommand('hiliteColor', false, 'var(--tint-yellow-bg)');
    } else if (fmt === 'link') {
      const selection = window.getSelection();
      const range = selection.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
      const editable = document.activeElement?.closest?.('.editable-text');
      const url = await promptDialog('Link URL:', 'https://');
      if (url && range) {
        editable?.focus();
        selection.removeAllRanges();
        selection.addRange(range);
        document.execCommand('createLink', false, url);
      }
    }
    // Trigger input event on active editable block to persist
    const active = document.activeElement?.closest?.('.editable-text');
    active?.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

// =========================================================================
// EMOJI & COVER PICKERS + FILE UPLOAD
// =========================================================================
export function openEmojiPicker(anchorEl, onPick) {
  openPopover(anchorEl, (pop) => {
    pop.innerHTML = `<div class="menu-section-label">Choose Icon</div><div class="emoji-grid"></div>`;
    const grid = pop.querySelector('.emoji-grid');
    for (const em of EMOJI_PALETTE) {
      const b = document.createElement('button');
      b.className = 'emoji-btn';
      b.textContent = em;
      b.onclick = () => {
        closePopover();
        onPick(em);
      };
      grid.appendChild(b);
    }
    const rm = document.createElement('button');
    rm.className = 'menu-item danger';
    rm.textContent = 'Remove icon';
    rm.onclick = () => {
      closePopover();
      onPick(null);
    };
    pop.appendChild(rm);
  });
}

export function openCoverPicker(anchorEl, page, callbacks) {
  openPopover(anchorEl, (pop) => {
    pop.style.minWidth = '290px';
    pop.innerHTML = `
      <div class="menu-section-label">Curated Gradients</div>
      <div class="cover-grid"></div>
      <div class="menu-divider"></div>
      <button class="menu-item" id="cov-upload"><span class="menu-item-icon">↥</span><span>Upload local image</span></button>
      <button class="menu-item" id="cov-url"><span class="menu-item-icon">🔗</span><span>Paste image URL</span></button>
    `;
    const grid = pop.querySelector('.cover-grid');
    for (const g of COVER_GRADIENTS) {
      const sw = document.createElement('button');
      sw.className = 'cover-swatch';
      sw.style.background = g.css;
      sw.title = g.name;
      sw.onclick = async () => {
        closePopover();
        await dispatch('update_page', { page_id: page.id, patch: { cover: { kind: 'gradient', css: g.css } } });
        await callbacks.reloadCurrentPage();
      };
      grid.appendChild(sw);
    }
    pop.querySelector('#cov-upload').onclick = async () => {
      closePopover();
      const uploaded = await promptLocalFileUpload(page.workspace_id, 'image/*');
      if (!uploaded) return;
      await dispatch('update_page', {
        page_id: page.id,
        patch: { cover: { kind: 'blob', blob_id: uploaded.meta.id, position_y: 0.5 } },
      });
      await callbacks.reloadCurrentPage();
      showToast('Cover uploaded & saved locally', 'success');
    };
    pop.querySelector('#cov-url').onclick = async () => {
      closePopover();
      const url = await promptDialog('Cover image URL:');
      if (!url) return;
      await dispatch('update_page', {
        page_id: page.id,
        patch: { cover: { kind: 'external', url: url.trim(), position_y: 0.5 } },
      });
      await callbacks.reloadCurrentPage();
    };
  }, true);
}

function promptLocalFileUpload(workspaceId, accept) {
  return new Promise((resolve) => {
    const inp = document.createElement('input');
    inp.type = 'file';
    inp.accept = accept || '*/*';
    inp.onchange = async () => {
      const file = inp.files?.[0];
      if (!file) return resolve(null);
      try {
        const res = await uploadBlob(workspaceId, file);
        resolve(res);
      } catch (err) {
        showToast(err.message, 'error');
        resolve(null);
      }
    };
    inp.click();
  });
}

// =========================================================================
// RICH TEXT HTML <-> SPAN SERIALIZATION
// =========================================================================
export function spansToHtml(spans) {
  if (!spans || spans.length === 0) return '';
  return spans.map((s) => {
    if (s.mention && s.mention.kind === 'page') {
      return `<span class="inline-mention" contenteditable="false" data-page-id="${escapeHtml(s.mention.page_id)}">📄 ${escapeHtml(s.text)}</span>`;
    }
    let out = escapeHtml(s.text || '');
    const a = s.annotations || {};
    if (a.code) out = `<code>${out}</code>`;
    if (a.bold) out = `<strong>${out}</strong>`;
    if (a.italic) out = `<em>${out}</em>`;
    if (a.underline) out = `<u>${out}</u>`;
    if (a.strikethrough) out = `<s>${out}</s>`;
    if (a.color && a.color.endsWith('_bg')) out = `<span class="bg-${escapeHtml(a.color)}">${out}</span>`;
    if (s.href) out = `<a href="${escapeHtml(s.href)}" target="_blank" rel="noopener">${out}</a>`;
    return out;
  }).join('');
}

export function htmlToSpans(root) {
  const spans = [];
  function walk(node, inherited) {
    if (node.nodeType === Node.TEXT_NODE) {
      if (node.nodeValue) {
        spans.push({
          text: node.nodeValue.replace(/\u00a0/g, ' '),
          annotations: { ...inherited.annotations },
          href: inherited.href || null,
          mention: null,
          is_equation: false,
        });
      }
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    if (node.classList.contains('inline-mention')) {
      const pid = node.dataset.pageId;
      const label = (node.textContent || '').replace(/^📄\s*/, '').trim();
      spans.push({
        text: label,
        annotations: {},
        href: null,
        mention: { kind: 'page', page_id: pid },
        is_equation: false,
      });
      return;
    }
    const next = {
      annotations: { ...inherited.annotations },
      href: inherited.href,
    };
    const tag = node.tagName.toLowerCase();
    if (tag === 'strong' || tag === 'b') next.annotations.bold = true;
    if (tag === 'em' || tag === 'i') next.annotations.italic = true;
    if (tag === 'u') next.annotations.underline = true;
    if (tag === 's' || tag === 'strike' || tag === 'del') next.annotations.strikethrough = true;
    if (tag === 'code') next.annotations.code = true;
    if (tag === 'a' && node.getAttribute('href')) next.href = node.getAttribute('href');
    if (node.style?.backgroundColor) next.annotations.color = 'yellow_bg';
    for (const child of node.childNodes) {
      walk(child, next);
    }
  }
  walk(root, { annotations: {}, href: null });
  return spans;
}

export function spansToPlain(spans) {
  return (spans || []).map((s) => s.text || '').join('');
}

function extractBlockPlainText(c) {
  if (!c) return '';
  if (c.rich_text) return spansToPlain(c.rich_text);
  if (c.title) return c.title;
  if (c.expression) return c.expression;
  if (c.url) return c.url;
  return '';
}

export function focusBlock(blockId, atEnd = true) {
  const el = document.querySelector(`[data-block-input-id="${blockId}"]`);
  if (!el) return;
  el.focus();
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    const pos = atEnd ? el.value.length : 0;
    el.setSelectionRange(pos, pos);
    return;
  }
  const range = document.createRange();
  range.selectNodeContents(el);
  range.collapse(!atEnd);
  const sel = window.getSelection();
  sel.removeAllRanges();
  sel.addRange(range);
}
