// Modals & Drawers: Cmd+K Search, Sync & Neon DB Settings, Templates,
// Knowledge Graph, Markdown Import, Comments, Version History, Side Peek, Page Menu

import { dispatch, configureNeon, getSyncConfig } from './api.js';
import { renderBlocksInto } from './editor.js';
import {
  state,
  escapeHtml,
  getPageEmoji,
  openModal,
  closeModal,
  openPopover,
  closePopover,
  showToast,
  formatRelativeTime,
  debounce,
} from './state.js';

// =========================================================================
// 1. CMD+K QUICK FIND & COMMAND PALETTE (SQLite FTS5)
// =========================================================================
export function openSearchModal(callbacks) {
  const backdrop = document.getElementById('modal-backdrop');
  const dialog = document.getElementById('modal-dialog');
  dialog.className = 'modal-dialog';
  dialog.innerHTML = `
    <div class="search-input-wrap">
      <span style="font-size:18px;color:var(--text-muted);">⌕</span>
      <input id="quick-search-input" class="search-input-bare" placeholder="Search pages, blocks, and database rows offline (FTS5)…" autocomplete="off" />
      <kbd class="kbd-hint">ESC</kbd>
    </div>
    <div class="modal-body" id="quick-search-results" style="padding:8px 10px 14px;"></div>
  `;
  backdrop.classList.remove('hidden');

  const input = dialog.querySelector('#quick-search-input');
  const resultsEl = dialog.querySelector('#quick-search-results');
  let hits = [];
  let selectedIdx = 0;

  async function runSearch(q) {
    if (!state.activeWorkspace) return;
    hits = await dispatch('search', { workspace_id: state.activeWorkspace.id, query: q, limit: 20 });
    selectedIdx = 0;
    renderHits();
  }

  function renderHits() {
    resultsEl.innerHTML = '';
    if (hits.length === 0) {
      resultsEl.innerHTML = `<div style="padding:20px;text-align:center;color:var(--text-muted);font-size:13.5px;">No matching notes found.</div>`;
      return;
    }
    hits.forEach((h, idx) => {
      const btn = document.createElement('button');
      btn.className = `search-hit ${idx === selectedIdx ? 'selected' : ''}`;
      const badge = h.entity_type === 'database_row' ? 'Row' : h.entity_type === 'block' ? 'Block' : 'Page';
      btn.innerHTML = `
        <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;">
          <span style="font-weight:600;font-size:13.5px;">📄 ${escapeHtml(h.title || 'Untitled')}</span>
          <span class="prop-pill pill-gray">${badge}</span>
        </div>
        ${h.snippet ? `<div style="font-size:12.5px;color:var(--text-secondary);">${h.snippet}</div>` : ''}
      `;
      btn.onclick = () => {
        closeModal();
        callbacks.selectPage(h.page_id);
      };
      resultsEl.appendChild(btn);
    });
  }

  const debounced = debounce((v) => runSearch(v), 120);
  input.oninput = () => debounced(input.value);
  input.onkeydown = (e) => {
    if (e.key === 'ArrowDown' && hits.length) {
      e.preventDefault();
      selectedIdx = (selectedIdx + 1) % hits.length;
      renderHits();
    } else if (e.key === 'ArrowUp' && hits.length) {
      e.preventDefault();
      selectedIdx = (selectedIdx - 1 + hits.length) % hits.length;
      renderHits();
    } else if (e.key === 'Enter' && hits[selectedIdx]) {
      e.preventDefault();
      closeModal();
      callbacks.selectPage(hits[selectedIdx].page_id);
    }
  };

  setTimeout(() => input.focus(), 10);
  runSearch('');
}

// =========================================================================
// 2. SYNC & NEON DB SETTINGS + LIVE OP-LOG & CONFLICT AUDIT MODAL
// =========================================================================
export async function openSyncModal(callbacks) {
  const [status, cfg, recentOps, conflicts] = await Promise.all([
    dispatch('sync_status'),
    getSyncConfig(),
    dispatch('list_recent_ops', { limit: 30 }),
    dispatch('list_conflicts', { limit: 30 }),
  ]);
  state.syncStatus = status;
  state.neonConfig = cfg;

  openModal('Offline Storage & Neon DB Cloud Sync', (body) => {
    let activeTab = 'connection';

    function render() {
      const s = state.syncStatus;
      const c = state.neonConfig;
      body.innerHTML = `
        <div class="sync-stat-grid">
          <div class="sync-stat-box">
            <div class="sync-stat-label">Status</div>
            <div class="sync-stat-val" style="font-size:14px;">${escapeHtml(s.state)}</div>
          </div>
          <div class="sync-stat-box">
            <div class="sync-stat-label">Pending Local Ops</div>
            <div class="sync-stat-val">${s.pending_ops_count}</div>
          </div>
          <div class="sync-stat-box">
            <div class="sync-stat-label">Neon Server Seq</div>
            <div class="sync-stat-val">#${s.last_server_seq}</div>
          </div>
          <div class="sync-stat-box">
            <div class="sync-stat-label">Last Synced</div>
            <div class="sync-stat-val" style="font-size:13px;">${escapeHtml(formatRelativeTime(s.last_synced_at))}</div>
          </div>
        </div>

        <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;border-bottom:1px solid var(--border-light);padding-bottom:8px;">
          <div style="display:flex;gap:4px;">
            <button class="btn btn-sm ${activeTab === 'connection' ? 'btn-primary' : ''}" data-tab="connection">Neon DB Connection</button>
            <button class="btn btn-sm ${activeTab === 'oplog' ? 'btn-primary' : ''}" data-tab="oplog">Op-Log (${recentOps.length})</button>
            <button class="btn btn-sm ${activeTab === 'conflicts' ? 'btn-primary' : ''}" data-tab="conflicts">Conflicts (${conflicts.length})</button>
          </div>
          <div style="display:flex;gap:6px;">
            <button class="btn btn-sm" id="modal-toggle-offline">${s.offline_mode ? 'Go Online' : 'Simulate Offline'}</button>
            <button class="btn btn-sm btn-primary" id="modal-sync-now" ${!s.cloud_configured || s.offline_mode ? 'disabled' : ''}>↻ Sync Now</button>
          </div>
        </div>

        <div id="sync-tab-panel"></div>
      `;

      body.querySelectorAll('[data-tab]').forEach((b) => {
        b.onclick = () => {
          activeTab = b.dataset.tab;
          render();
        };
      });

      body.querySelector('#modal-toggle-offline').onclick = async () => {
        const next = await dispatch('set_offline_mode', { offline: !state.syncStatus.offline_mode });
        state.syncStatus = next;
        callbacks.renderSyncBadges();
        render();
      };

      body.querySelector('#modal-sync-now').onclick = async () => {
        try {
          const rep = await dispatch('sync_now');
          showToast(`Synced! Pushed ${rep.pushed_ops}, pulled ${rep.pulled_ops} ops (${rep.duration_ms}ms)`, 'success');
          await callbacks.refreshWorkspace();
          await callbacks.reloadCurrentPage();
          closeModal();
          openSyncModal(callbacks);
        } catch (err) {
          showToast(err.message, 'error');
        }
      };

      const panel = body.querySelector('#sync-tab-panel');
      if (activeTab === 'connection') {
        panel.innerHTML = `
          <div style="font-size:12.5px;color:var(--text-secondary);margin-bottom:12px;">
            Device ID: <code>${escapeHtml(s.device_id)}</code> · Local engine: <strong>SQLite WAL + FTS5</strong> ·
            Cloud: <strong>${c.configured ? `${escapeHtml(c.host)} / ${escapeHtml(c.database)}` : 'Not connected'}</strong>
          </div>
          ${s.last_error ? `<div style="padding:10px 12px;border-radius:6px;background:var(--danger-soft);color:var(--danger);font-size:12.5px;margin-bottom:12px;">${escapeHtml(s.last_error)}</div>` : ''}
          <div class="field-group">
            <label class="field-label">Neon DB Connection String (PostgreSQL)</label>
            <input id="neon-url-input" class="text-input" type="password" placeholder="postgresql://user:password@ep-xxx-pooler.region.aws.neon.tech/neondb?sslmode=require" />
            <div style="font-size:11.5px;color:var(--text-muted);margin-top:4px;">
              Copy directly from your Neon Console. Supports pooled (<code>-pooler</code>), direct endpoints, <code>channel_binding=require</code>, and local Postgres.
            </div>
          </div>
          <div class="field-group">
            <label class="field-label">Transport Protocol</label>
            <select id="neon-mode-select" class="select-input">
              <option value="postgres_wire" ${c.mode === 'postgres_wire' ? 'selected' : ''}>PostgreSQL Wire Protocol (TLS + SNI via rustls)</option>
              <option value="neon_http_sql" ${c.mode === 'neon_http_sql' ? 'selected' : ''}>Neon Serverless HTTP SQL (POST https://host/sql — firewall &amp; mobile friendly)</option>
            </select>
          </div>
          <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;margin-top:16px;">
            ${c.configured ? `<button class="btn btn-danger btn-sm" id="btn-neon-disconnect">Disconnect Neon</button>` : '<span></span>'}
            <div style="display:flex;gap:8px;">
              <button class="btn" id="btn-neon-test">Test &amp; Save</button>
              <button class="btn btn-primary" id="btn-neon-connect-sync">Connect &amp; Sync Now</button>
            </div>
          </div>
        `;

        const handleSave = async (syncImmediately) => {
          const url = panel.querySelector('#neon-url-input').value.trim();
          const mode = panel.querySelector('#neon-mode-select').value;
          if (!url) return showToast('Paste a Neon PostgreSQL connection string first', 'error');
          try {
            const res = await configureNeon({
              connection_string: url,
              mode,
              test_connection: true,
              sync_immediately: syncImmediately,
            });
            state.neonConfig = res.config;
            state.syncStatus = res.status;
            callbacks.renderSyncBadges();
            showToast(res.connection_info || 'Connected to Neon DB!', 'success');
            if (syncImmediately) {
              await callbacks.refreshWorkspace();
              await callbacks.reloadCurrentPage();
            }
            closeModal();
            openSyncModal(callbacks);
          } catch (err) {
            showToast(err.message, 'error');
          }
        };

        panel.querySelector('#btn-neon-test').onclick = () => handleSave(false);
        panel.querySelector('#btn-neon-connect-sync').onclick = () => handleSave(true);
        const discBtn = panel.querySelector('#btn-neon-disconnect');
        if (discBtn) {
          discBtn.onclick = async () => {
            const res = await configureNeon({ connection_string: '', mode: 'postgres_wire', test_connection: false, sync_immediately: false });
            state.neonConfig = res.config;
            state.syncStatus = res.status;
            callbacks.renderSyncBadges();
            showToast('Disconnected from Neon DB (local offline mode continues)');
            render();
          };
        }
      } else if (activeTab === 'oplog') {
        if (recentOps.length === 0) {
          panel.innerHTML = `<div style="padding:18px;color:var(--text-muted);font-size:13px;">No operations recorded yet.</div>`;
        } else {
          panel.innerHTML = recentOps.map((op) => `
            <div class="op-card">
              <div class="snapshot-meta">
                <span><strong>${escapeHtml(op.entity_type)}</strong> · ${escapeHtml(op.op_kind)} · <code>${escapeHtml(op.entity_id.slice(0, 8))}</code></span>
                <span class="prop-pill ${op.synced ? 'pill-green' : 'pill-yellow'}">${op.synced ? `Synced #${op.server_seq ?? '?'}` : 'Pending offline'}</span>
              </div>
              <div style="font-size:11.5px;color:var(--text-muted);font-family:var(--font-mono);">
                HLC: ${op.hlc.ts_ms}:${op.hlc.counter}@${escapeHtml(op.hlc.node_id)}
              </div>
            </div>
          `).join('');
        }
      } else {
        if (conflicts.length === 0) {
          panel.innerHTML = `<div style="padding:18px;color:var(--text-muted);font-size:13px;">No same-field sync conflicts recorded. Disjoint offline edits merge automatically with zero conflicts.</div>`;
        } else {
          panel.innerHTML = `
            <div style="display:flex;justify-content:flex-end;margin-bottom:10px;">
              <button class="btn btn-sm" id="btn-clear-conflicts">Clear audit log</button>
            </div>
            ${conflicts.map((cf) => `
              <div class="conflict-card">
                <div class="snapshot-meta">
                  <span><strong>${escapeHtml(cf.entity_type)}.${escapeHtml(cf.field_name)}</strong></span>
                  <span class="prop-pill pill-orange">Winner: ${escapeHtml(cf.winner)}</span>
                </div>
                <div style="font-size:12px;color:var(--text-secondary);">
                  Local: <code>${escapeHtml(JSON.stringify(cf.local_value))}</code><br/>
                  Remote: <code>${escapeHtml(JSON.stringify(cf.remote_value))}</code>
                </div>
              </div>
            `).join('')}
          `;
          panel.querySelector('#btn-clear-conflicts').onclick = async () => {
            await dispatch('clear_conflicts');
            showToast('Cleared conflict audit log');
            closeModal();
            openSyncModal(callbacks);
          };
        }
      }
    }

    render();
  }, { wide: true });
}

// =========================================================================
// 3. TEMPLATE GALLERY MODAL
// =========================================================================
export async function openTemplatesModal(callbacks) {
  const templates = await dispatch('list_templates', { workspace_id: state.activeWorkspace.id });
  openModal('Template Gallery', (body) => {
    const grid = document.createElement('div');
    grid.className = 'template-grid';
    for (const t of templates) {
      const card = document.createElement('div');
      card.className = 'template-card';
      const bg = t.cover?.kind === 'gradient' ? t.cover.css : 'var(--bg-subtle)';
      card.innerHTML = `
        <div class="template-banner" style="background:${bg}">${escapeHtml(getPageEmoji(t.icon))}</div>
        <div class="template-body">
          <div class="template-cat">${escapeHtml(t.category)}</div>
          <div class="template-name">${escapeHtml(t.name)}</div>
          <div class="template-desc">${escapeHtml(t.description)}</div>
        </div>
      `;
      card.onclick = async () => {
        closeModal();
        const page = await dispatch('apply_template', {
          workspace_id: state.activeWorkspace.id,
          parent_id: null,
          template_id: t.id,
        });
        await callbacks.refreshWorkspace();
        await callbacks.selectPage(page.id);
        showToast(`Created page from "${t.name}"`, 'success');
      };
      grid.appendChild(card);
    }
    body.appendChild(grid);
  }, { wide: true });
}

// =========================================================================
// 4. INTERACTIVE KNOWLEDGE GRAPH MODAL
// =========================================================================
export async function openGraphModal(callbacks) {
  const graph = await dispatch('get_knowledge_graph', { workspace_id: state.activeWorkspace.id });
  openModal('Workspace Knowledge Graph', (body) => {
    const w = 800;
    const h = 500;
    const cx = w / 2;
    const cy = 240;
    const nodes = graph.nodes || [];
    const edges = graph.edges || [];

    // Arrange nodes in elliptical rings with collision avoidance for readable labels
    const roots = nodes.filter((n) => !n.parent_id && !n.is_database_row);
    const others = nodes.filter((n) => n.parent_id || n.is_database_row);
    const pos = new Map();

    const clampNode = (p, label) => {
      const marginX = Math.max(78, Math.ceil((label.length * 6.8 + 16) / 2));
      p.x = Math.max(marginX, Math.min(w - marginX, p.x));
      p.y = Math.max(34, Math.min(h - 38, p.y));
    };

    const placed = [];
    roots.forEach((n, i) => {
      const ang = (i / Math.max(1, roots.length)) * Math.PI * 2 - Math.PI / 2;
      const rx = roots.length === 1 ? 0 : 120;
      const ry = roots.length === 1 ? 0 : 78;
      const fullTitle = n.title || 'Untitled';
      const label = fullTitle.length > 18 ? `${fullTitle.slice(0, 17)}…` : fullTitle;
      const item = { x: cx + Math.cos(ang) * rx, y: cy + Math.sin(ang) * ry, node: n, label, fullTitle };
      clampNode(item, label);
      pos.set(n.id, item);
      placed.push(item);
    });
    others.forEach((n, i) => {
      const ang = (i / Math.max(1, others.length)) * Math.PI * 2 - Math.PI / 3;
      const rx = 290 + (i % 2) * 34;
      const ry = 170 + (i % 2) * 20;
      const fullTitle = n.title || 'Untitled';
      const label = fullTitle.length > 18 ? `${fullTitle.slice(0, 17)}…` : fullTitle;
      const item = { x: cx + Math.cos(ang) * rx, y: cy + Math.sin(ang) * ry, node: n, label, fullTitle };
      clampNode(item, label);
      pos.set(n.id, item);
      placed.push(item);
    });

    // Repel overlapping label bounding boxes cleanly
    const padX = 8;
    const padY = 6;
    const boxH = 24;
    for (let iter = 0; iter < 6; iter++) {
      for (let i = 0; i < placed.length; i++) {
        for (let j = i + 1; j < placed.length; j++) {
          const a = placed[i];
          const b = placed[j];
          const aw = Math.max(60, a.label.length * 6.8 + 12);
          const bw = Math.max(60, b.label.length * 6.8 + 12);
          const minDx = (aw + bw) / 2 + padX;
          const minDy = boxH + padY;
          const dx = b.x - a.x;
          const dy = b.y - a.y;
          const overlapX = minDx - Math.abs(dx);
          const overlapY = minDy - Math.abs(dy);
          if (overlapX > 0 && overlapY > 0) {
            if (overlapX < overlapY) {
              const shift = overlapX / 2 + 1;
              const dir = dx >= 0 ? 1 : -1;
              a.x -= dir * shift;
              b.x += dir * shift;
            } else {
              const shift = overlapY / 2 + 1;
              const dir = dy >= 0 ? 1 : -1;
              a.y -= dir * shift;
              b.y += dir * shift;
            }
            clampNode(a, a.label);
            clampNode(b, b.label);
          }
        }
      }
    }

    const linesSvg = edges.map((e) => {
      const a = pos.get(e.source);
      const b = pos.get(e.target);
      if (!a || !b) return '';
      const isMention = e.kind === 'mention';
      return `<line x1="${a.x}" y1="${a.y}" x2="${b.x}" y2="${b.y}"
        stroke="${isMention ? 'var(--accent)' : 'var(--border-strong)'}"
        stroke-width="${isMention ? 2 : 1.2}"
        stroke-dasharray="${isMention ? '' : '4 3'}" />`;
    }).join('');

    const nodesSvg = nodes.map((n) => {
      const p = pos.get(n.id);
      const rad = n.is_database_row ? 13 : 18;
      const fill = n.id === state.currentPageId ? 'var(--accent)' : 'var(--bg-elevated)';
      const stroke = n.id === state.currentPageId ? 'var(--accent)' : 'var(--border-strong)';
      return `
        <g class="graph-node-g" data-pid="${escapeHtml(n.id)}" style="cursor:pointer;">
          <title>${escapeHtml(p.fullTitle)}</title>
          <circle cx="${p.x}" cy="${p.y}" r="${rad}" fill="${fill}" stroke="${stroke}" stroke-width="1.6" />
          <text x="${p.x}" y="${p.y + 4}" text-anchor="middle" font-size="12">${escapeHtml(n.icon || '📄')}</text>
          <text x="${p.x}" y="${p.y + rad + 13}" text-anchor="middle" font-size="11" fill="var(--text-primary)" font-weight="500">${escapeHtml(p.label)}</text>
        </g>
      `;
    }).join('');

    body.innerHTML = `
      <div style="font-size:12.5px;color:var(--text-secondary);margin-bottom:10px;display:flex;justify-content:space-between;">
        <span>${nodes.length} pages · ${edges.length} connections (solid blue = <code>[[mention]]</code> backlinks, dashed = page hierarchy)</span>
        <span>Click any node to jump to page</span>
      </div>
      <svg class="graph-svg" viewBox="0 0 ${w} ${h}">
        ${linesSvg}
        ${nodesSvg}
      </svg>
    `;
    body.querySelectorAll('.graph-node-g').forEach((g) => {
      g.onclick = () => {
        closeModal();
        callbacks.selectPage(g.dataset.pid);
      };
    });
  }, { wide: true });
}

// =========================================================================
// 5. MARKDOWN IMPORT MODAL
// =========================================================================
export function openImportMarkdownModal(callbacks) {
  openModal('Import Markdown into Notra', (body) => {
    body.innerHTML = `
      <div class="field-group">
        <label class="field-label">Upload .md File (optional)</label>
        <input id="md-file-input" type="file" accept=".md,.markdown,.txt" />
      </div>
      <div class="field-group">
        <label class="field-label">Or Paste Markdown Content</label>
        <textarea id="md-text-input" class="textarea-input" style="min-height:200px;" placeholder="# My Imported Note\n\n- [ ] Task one\n- [x] Task two\n\n> [!NOTE] Converted natively into Notra blocks!"></textarea>
      </div>
      <div style="display:flex;justify-content:flex-end;gap:8px;">
        <button class="btn" id="md-cancel">Cancel</button>
        <button class="btn btn-primary" id="md-import-go">Import Page</button>
      </div>
    `;
    const ta = body.querySelector('#md-text-input');
    body.querySelector('#md-file-input').onchange = async (e) => {
      const f = e.target.files?.[0];
      if (!f) return;
      ta.value = await f.text();
    };
    body.querySelector('#md-cancel').onclick = closeModal;
    body.querySelector('#md-import-go').onclick = async () => {
      const md = ta.value;
      if (!md.trim()) return showToast('Paste or select Markdown first', 'error');
      const page = await dispatch('import_markdown', {
        workspace_id: state.activeWorkspace.id,
        parent_id: null,
        fallback_title: 'Imported Markdown',
        markdown: md,
      });
      closeModal();
      await callbacks.refreshWorkspace();
      await callbacks.selectPage(page.id);
      showToast(`Imported "${page.title}"`, 'success');
    };
  });
}

// =========================================================================
// 6. RIGHT DRAWERS: COMMENTS, VERSION HISTORY, AND DATABASE SIDE PEEK
// =========================================================================
export function closeRightDrawer() {
  state.drawerMode = null;
  document.getElementById('right-drawer').classList.add('hidden');
  document.getElementById('right-drawer').classList.remove('side-peek');
  document.getElementById('drawer-expand-page').classList.add('hidden');
}

export async function openCommentsDrawer(pageId, blockId = null, callbacks) {
  state.drawerMode = 'comments';
  const drawer = document.getElementById('right-drawer');
  drawer.classList.remove('hidden', 'side-peek');
  document.getElementById('drawer-expand-page').classList.add('hidden');
  document.getElementById('drawer-title').textContent = blockId ? 'Block Comments' : 'Page Comments';

  const comments = await dispatch('list_comments', { page_id: pageId });
  const body = document.getElementById('drawer-body');
  body.innerHTML = `
    <div style="margin-bottom:16px;">
      <textarea id="new-comment-body" class="textarea-input" style="min-height:72px;font-family:var(--font-sans);" placeholder="Write a comment…"></textarea>
      <div style="display:flex;justify-content:flex-end;margin-top:6px;">
        <button class="btn btn-primary btn-sm" id="btn-post-comment">Post Comment</button>
      </div>
    </div>
    <div id="comments-list-slot"></div>
  `;

  body.querySelector('#btn-post-comment').onclick = async () => {
    const text = body.querySelector('#new-comment-body').value.trim();
    if (!text) return;
    await dispatch('add_comment', {
      page_id: pageId,
      block_id: blockId,
      parent_comment_id: null,
      author: 'You',
      body: text,
    });
    await callbacks.reloadCurrentPage();
    await openCommentsDrawer(pageId, blockId, callbacks);
  };

  const slot = body.querySelector('#comments-list-slot');
  if (comments.length === 0) {
    slot.innerHTML = `<div style="color:var(--text-muted);font-size:13px;">No comments on this page yet.</div>`;
  } else {
    for (const c of comments) {
      const card = document.createElement('div');
      card.className = `comment-card ${c.resolved ? 'resolved' : ''}`;
      card.innerHTML = `
        <div class="comment-meta">
          <span class="comment-author">${escapeHtml(c.author)}</span>
          <span>${escapeHtml(formatRelativeTime(c.created_at))}</span>
        </div>
        <div class="comment-body">${escapeHtml(c.body)}</div>
        <div style="display:flex;gap:6px;">
          <button class="btn btn-sm" data-c="resolve">${c.resolved ? 'Reopen' : '✓ Resolve'}</button>
          <button class="btn btn-sm btn-danger" data-c="delete">Delete</button>
        </div>
      `;
      card.querySelector('[data-c="resolve"]').onclick = async () => {
        await dispatch('resolve_comment', { comment_id: c.id, resolved: !c.resolved });
        await callbacks.reloadCurrentPage();
        await openCommentsDrawer(pageId, blockId, callbacks);
      };
      card.querySelector('[data-c="delete"]').onclick = async () => {
        await dispatch('delete_comment', { comment_id: c.id });
        await callbacks.reloadCurrentPage();
        await openCommentsDrawer(pageId, blockId, callbacks);
      };
      slot.appendChild(card);
    }
  }
}

export async function openHistoryDrawer(pageId, callbacks) {
  state.drawerMode = 'history';
  const drawer = document.getElementById('right-drawer');
  drawer.classList.remove('hidden', 'side-peek');
  document.getElementById('drawer-expand-page').classList.add('hidden');
  document.getElementById('drawer-title').textContent = 'Page Version History';

  const snapshots = await dispatch('list_snapshots', { page_id: pageId });
  const body = document.getElementById('drawer-body');
  body.innerHTML = `
    <div style="display:flex;align-items:center;gap:6px;margin-bottom:16px;">
      <input id="snap-label-input" class="text-input" style="flex:1;min-width:0;" placeholder="Snapshot label (optional)…" />
      <button class="btn btn-primary btn-sm" id="btn-take-snap" style="white-space:nowrap;flex-shrink:0;">Save Version</button>
    </div>
    <div id="snapshots-slot"></div>
  `;

  body.querySelector('#btn-take-snap').onclick = async () => {
    const label = body.querySelector('#snap-label-input').value.trim() || null;
    await dispatch('create_snapshot', { page_id: pageId, label, author: 'You' });
    showToast('Version snapshot saved', 'success');
    await openHistoryDrawer(pageId, callbacks);
  };

  const slot = body.querySelector('#snapshots-slot');
  if (snapshots.length === 0) {
    slot.innerHTML = `<div style="color:var(--text-muted);font-size:13px;">No snapshots saved yet. Click "Save Version" to capture a restore point.</div>`;
  } else {
    for (const s of snapshots) {
      const card = document.createElement('div');
      card.className = 'snapshot-card';
      card.innerHTML = `
        <div class="snapshot-meta">
          <strong>${escapeHtml(s.label)}</strong>
          <span>${escapeHtml(formatRelativeTime(s.created_at))}</span>
        </div>
        <div style="font-size:12.5px;color:var(--text-secondary);margin-bottom:8px;">
          Title: "${escapeHtml(s.page_data?.title || '')}" · ${s.blocks?.length || 0} blocks · by ${escapeHtml(s.author)}
        </div>
        <button class="btn btn-sm" data-restore="${escapeHtml(s.id)}">↩ Restore this version</button>
      `;
      card.querySelector('[data-restore]').onclick = async () => {
        if (!confirm(`Restore page to "${s.label}"? A safety backup of the current state will be saved automatically.`)) return;
        await dispatch('restore_snapshot', { snapshot_id: s.id });
        showToast('Restored version snapshot', 'success');
        await callbacks.refreshWorkspace();
        await callbacks.reloadCurrentPage();
        await openHistoryDrawer(pageId, callbacks);
      };
      slot.appendChild(card);
    }
  }
}

export async function openRowSidePeek(db, cr, callbacks) {
  const row = cr.row || cr;
  const computed = cr.computed || {};
  state.drawerMode = 'peek';
  state.peekPageId = row.page_id;
  const drawer = document.getElementById('right-drawer');
  drawer.classList.remove('hidden');
  drawer.classList.add('side-peek');

  const expandBtn = document.getElementById('drawer-expand-page');
  expandBtn.classList.remove('hidden');
  expandBtn.onclick = () => {
    closeRightDrawer();
    callbacks.selectPage(row.page_id);
  };

  const bundle = await dispatch('get_page_bundle', { page_id: row.page_id });
  document.getElementById('drawer-title').textContent = `${getPageEmoji(bundle.page.icon)} ${bundle.page.title || 'Untitled'}`;

  const body = document.getElementById('drawer-body');
  body.innerHTML = `
    <div style="margin-bottom:18px;padding-bottom:14px;border-bottom:1px solid var(--border-light);">
      <h2 style="margin:0 0 12px;font-size:24px;font-weight:700;">${escapeHtml(bundle.page.title || 'Untitled')}</h2>
      <div style="display:flex;flex-direction:column;gap:8px;" id="peek-props"></div>
    </div>
    <div style="font-size:12px;font-weight:600;color:var(--text-muted);text-transform:uppercase;letter-spacing:0.04em;margin-bottom:10px;">Page Notes</div>
    <div id="peek-blocks"></div>
    <button class="ghost-btn" id="peek-add-block" style="margin-top:8px;">+ Add note block</button>
  `;

  const propsSlot = body.querySelector('#peek-props');
  for (const prop of db.properties) {
    if (prop.property_type.type === 'title') continue;
    const val = computed[prop.id] || row.properties?.[prop.id];
    const display =
      val?.value?.start ||
      (Array.isArray(val?.value) ? val.value.join(', ') : val?.value ?? '—');
    const isFormula = prop.property_type.type === 'formula' || prop.property_type.type === 'rollup';
    const pRow = document.createElement('div');
    pRow.style.cssText = 'display:grid;grid-template-columns:140px 1fr;gap:8px;align-items:center;font-size:13px;';
    pRow.innerHTML = `
      <span style="color:var(--text-muted);">${escapeHtml(prop.name)}</span>
      <span>${isFormula ? `<span class="formula-badge">ƒ ${escapeHtml(String(display))}</span>` : escapeHtml(String(display))}</span>
    `;
    propsSlot.appendChild(pRow);
  }

  const blocksSlot = body.querySelector('#peek-blocks');
  renderBlocksInto(blocksSlot, bundle.page, bundle.blocks, bundle.synced_sources || {}, false, {
    ...callbacks,
    reloadCurrentPage: () => openRowSidePeek(db, cr, callbacks),
  });

  body.querySelector('#peek-add-block').onclick = async () => {
    await dispatch('create_block', {
      page_id: row.page_id,
      parent_block_id: null,
      after_block_id: bundle.blocks[bundle.blocks.length - 1]?.id || null,
      before_block_id: null,
      content: { type: 'paragraph', rich_text: [], color: 'default' },
    });
    await openRowSidePeek(db, cr, callbacks);
  };
}

// =========================================================================
// 7. PAGE SETTINGS MENU (`•••`)
// =========================================================================
export function openPageSettingsMenu(anchorEl, page, callbacks) {
  openPopover(anchorEl, (pop) => {
    pop.style.minWidth = '250px';
    const st = page.style || {};
    pop.innerHTML = `
      <div class="menu-section-label">Typography</div>
      <div style="display:grid;grid-template-columns:repeat(3,1fr);gap:4px;padding:4px 6px;">
        <button class="btn btn-sm ${st.font === 'sans' || !st.font ? 'btn-primary' : ''}" data-font="sans">Sans</button>
        <button class="btn btn-sm ${st.font === 'serif' ? 'btn-primary' : ''}" data-font="serif" style="font-family:var(--font-serif);">Serif</button>
        <button class="btn btn-sm ${st.font === 'mono' ? 'btn-primary' : ''}" data-font="mono" style="font-family:var(--font-mono);">Mono</button>
      </div>
      <div class="menu-divider"></div>
      <button class="menu-item" data-tog="small_text"><span class="menu-item-icon">Aa</span><span style="flex:1;">Small text</span><span>${st.small_text ? 'ON' : 'OFF'}</span></button>
      <button class="menu-item" data-tog="full_width"><span class="menu-item-icon">↔</span><span style="flex:1;">Full width</span><span>${st.full_width ? 'ON' : 'OFF'}</span></button>
      <button class="menu-item" data-tog="locked"><span class="menu-item-icon">🔒</span><span style="flex:1;">Lock page</span><span>${st.locked ? 'ON' : 'OFF'}</span></button>
      <div class="menu-divider"></div>
      <button class="menu-item" data-act="exp-md"><span class="menu-item-icon">↓</span><span>Export Markdown (.md)</span></button>
      <button class="menu-item" data-act="exp-html"><span class="menu-item-icon">↓</span><span>Export HTML (.html)</span></button>
      <button class="menu-item" data-act="exp-json"><span class="menu-item-icon">{ }</span><span>Export Workspace JSON</span></button>
      <div class="menu-divider"></div>
      <button class="menu-item" data-act="save-tmpl"><span class="menu-item-icon">◫</span><span>Save as Template</span></button>
      <button class="menu-item" data-act="dup"><span class="menu-item-icon">⧉</span><span>Duplicate page</span></button>
      <button class="menu-item danger" data-act="trash"><span class="menu-item-icon">⌫</span><span>Move to Trash</span></button>
    `;

    pop.querySelectorAll('[data-font]').forEach((b) => {
      b.onclick = async () => {
        closePopover();
        await dispatch('update_page', { page_id: page.id, patch: { style: { ...st, font: b.dataset.font } } });
        await callbacks.reloadCurrentPage();
      };
    });
    pop.querySelectorAll('[data-tog]').forEach((b) => {
      b.onclick = async () => {
        const key = b.dataset.tog;
        closePopover();
        await dispatch('update_page', { page_id: page.id, patch: { style: { ...st, [key]: !st[key] } } });
        await callbacks.reloadCurrentPage();
      };
    });
    pop.querySelector('[data-act="exp-md"]').onclick = () => {
      closePopover();
      window.open(`/api/v1/export/page/${encodeURIComponent(page.id)}/markdown`, '_blank');
    };
    pop.querySelector('[data-act="exp-html"]').onclick = () => {
      closePopover();
      window.open(`/api/v1/export/page/${encodeURIComponent(page.id)}/html`, '_blank');
    };
    pop.querySelector('[data-act="exp-json"]').onclick = async () => {
      closePopover();
      const data = await dispatch('export_workspace_json', { workspace_id: page.workspace_id });
      const jsonStr = JSON.stringify(data, null, 2);
      if (window.__NOTRA_MACOS__ && window.webkit?.messageHandlers?.notraNative) {
        window.webkit.messageHandlers.notraNative.postMessage({
          type: 'saveFile',
          filename: 'notra-workspace.json',
          content: jsonStr,
        });
        return;
      }
      const blob = new Blob([jsonStr], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = 'notra-workspace.json';
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 5000);
      showToast('Exported workspace JSON');
    };
    pop.querySelector('[data-act="save-tmpl"]').onclick = async () => {
      closePopover();
      await dispatch('update_page', { page_id: page.id, patch: { is_template: true } });
      showToast('Saved page to Template Gallery!', 'success');
      await callbacks.refreshWorkspace();
    };
    pop.querySelector('[data-act="dup"]').onclick = async () => {
      closePopover();
      const copy = await dispatch('duplicate_page', { page_id: page.id });
      await callbacks.refreshWorkspace();
      await callbacks.selectPage(copy.id);
      showToast('Page duplicated');
    };
    pop.querySelector('[data-act="trash"]').onclick = async () => {
      closePopover();
      await dispatch('soft_delete_page', { page_id: page.id });
      showToast('Moved to Trash');
      await callbacks.refreshWorkspace(true);
    };
  }, true);
}
