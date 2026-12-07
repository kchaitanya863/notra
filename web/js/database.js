// Multi-View Relational Database Engine UI (Table, Kanban Board, Calendar, Gallery, List)

import { dispatch } from './api.js';
import {
  state,
  escapeHtml,
  openPopover,
  closePopover,
  openModal,
  closeModal,
  showToast,
} from './state.js';

let draggedRowId = null;

export async function renderDatabaseEmbed(container, databaseId, callbacks) {
  container.innerHTML = `<div class="db-embed"><div style="padding:18px;color:var(--text-muted);font-size:13px;">Loading database…</div></div>`;
  try {
    const viewId = state.activeDbViews.get(databaseId) || null;
    const filter = state.dbFilterDrafts.get(databaseId) || null;
    const sorts = state.dbSortDrafts.get(databaseId) || null;
    const result = await dispatch('query_database', {
      database_id: databaseId,
      view_id: viewId,
      filter,
      sorts,
    });
    const db = result.database;
    const activeView = result.view || db.views[0];
    if (activeView) {
      state.activeDbViews.set(databaseId, activeView.id);
    }

    const wrap = document.createElement('div');
    wrap.className = 'db-embed';
    wrap.dataset.databaseId = databaseId;

    // Header
    const header = document.createElement('div');
    header.className = 'db-header';
    header.innerHTML = `
      <div class="db-title-group">
        <span>${escapeHtml(db.icon || '🗃️')}</span>
        <span class="db-title">${escapeHtml(db.title)}</span>
        <span class="prop-pill pill-gray">${result.total_count} items</span>
      </div>
    `;
    wrap.appendChild(header);

    // Toolbar (View Tabs + Filter / Sort / Add Property / + New)
    const toolbar = document.createElement('div');
    toolbar.className = 'db-toolbar';

    const tabsEl = document.createElement('div');
    tabsEl.className = 'db-view-tabs';
    for (const v of db.views) {
      const icon = viewTypeIcon(v.view_type);
      const tab = document.createElement('button');
      tab.className = `db-view-tab ${activeView && activeView.id === v.id ? 'active' : ''}`;
      tab.textContent = `${icon} ${v.name}`;
      tab.onclick = () => {
        state.activeDbViews.set(databaseId, v.id);
        renderDatabaseEmbed(container, databaseId, callbacks);
      };
      tabsEl.appendChild(tab);
    }

    const actionsEl = document.createElement('div');
    actionsEl.className = 'db-actions';

    const activeFilterCount = (filter?.conditions?.length || 0);
    const activeSortCount = (sorts?.length || 0);

    const filterBtn = document.createElement('button');
    filterBtn.className = 'btn btn-sm';
    filterBtn.textContent = activeFilterCount ? `Filter (${activeFilterCount})` : 'Filter';
    filterBtn.onclick = (e) => openFilterPopover(e.currentTarget, db, container, callbacks);

    const sortBtn = document.createElement('button');
    sortBtn.className = 'btn btn-sm';
    sortBtn.textContent = activeSortCount ? `Sort (${activeSortCount})` : 'Sort';
    sortBtn.onclick = (e) => openSortPopover(e.currentTarget, db, container, callbacks);

    const addPropBtn = document.createElement('button');
    addPropBtn.className = 'btn btn-sm';
    addPropBtn.textContent = '+ Column';
    addPropBtn.onclick = () => openAddPropertyModal(db, container, callbacks);

    const newRowBtn = document.createElement('button');
    newRowBtn.className = 'btn btn-sm btn-primary';
    newRowBtn.textContent = 'New';
    newRowBtn.onclick = async () => {
      await createNewRow(db, {}, container, callbacks);
    };

    actionsEl.append(filterBtn, sortBtn, addPropBtn, newRowBtn);
    toolbar.append(tabsEl, actionsEl);
    wrap.appendChild(toolbar);

    // Active filter/sort chips bar
    if (activeFilterCount > 0 || activeSortCount > 0) {
      const bar = document.createElement('div');
      bar.className = 'db-filter-bar';
      if (activeFilterCount > 0) {
        for (let i = 0; i < filter.conditions.length; i++) {
          const c = filter.conditions[i];
          const p = db.properties.find((x) => x.id === c.property_id);
          const chip = document.createElement('span');
          chip.className = 'prop-pill pill-blue';
          chip.innerHTML = `${escapeHtml(p?.name || c.property_id)} ${escapeHtml(c.op.replace(/_/g, ' '))} "${escapeHtml(c.value ?? '')}" <button style="border:none;background:none;cursor:pointer;padding:0 2px;font-weight:700;">×</button>`;
          chip.querySelector('button').onclick = () => {
            filter.conditions.splice(i, 1);
            if (filter.conditions.length === 0) state.dbFilterDrafts.delete(databaseId);
            renderDatabaseEmbed(container, databaseId, callbacks);
          };
          bar.appendChild(chip);
        }
      }
      if (activeSortCount > 0) {
        for (let i = 0; i < sorts.length; i++) {
          const s = sorts[i];
          const p = db.properties.find((x) => x.id === s.property_id);
          const chip = document.createElement('span');
          chip.className = 'prop-pill pill-purple';
          chip.innerHTML = `Sort: ${escapeHtml(p?.name || s.property_id)} (${s.direction}) <button style="border:none;background:none;cursor:pointer;padding:0 2px;font-weight:700;">×</button>`;
          chip.querySelector('button').onclick = () => {
            sorts.splice(i, 1);
            if (sorts.length === 0) state.dbSortDrafts.delete(databaseId);
            renderDatabaseEmbed(container, databaseId, callbacks);
          };
          bar.appendChild(chip);
        }
      }
      wrap.appendChild(bar);
    }

    // View Body
    const bodyEl = document.createElement('div');
    const viewType = activeView?.view_type || 'table';
    if (viewType === 'table') {
      renderTableView(bodyEl, result, container, callbacks);
    } else if (viewType === 'board') {
      renderBoardView(bodyEl, result, container, callbacks);
    } else if (viewType === 'calendar') {
      renderCalendarView(bodyEl, result, container, callbacks);
    } else if (viewType === 'gallery') {
      renderGalleryView(bodyEl, result, container, callbacks);
    } else {
      renderListView(bodyEl, result, container, callbacks);
    }
    wrap.appendChild(bodyEl);

    container.innerHTML = '';
    container.appendChild(wrap);
  } catch (err) {
    container.innerHTML = `<div class="db-embed" style="padding:14px;color:var(--danger);">Failed to render database: ${escapeHtml(err.message)}</div>`;
  }
}

function viewTypeIcon(vt) {
  switch (vt) {
    case 'table': return '⊞';
    case 'board': return '▥';
    case 'calendar': return '▦';
    case 'gallery': return '◫';
    case 'list': return '☰';
    default: return '⊞';
  }
}

function getEffectiveValue(cr, propId) {
  return cr.computed?.[propId] || cr.row.properties?.[propId] || { type: 'empty' };
}

function optionColor(prop, valName) {
  const opts = prop.property_type?.options || [];
  const found = opts.find((o) => o.name === valName || o.id === valName);
  return found?.color || 'gray';
}

function renderPropertyBadge(prop, val) {
  if (!val || val.type === 'empty') return '';
  if (val.type === 'status' || val.type === 'select') {
    if (!val.value) return '';
    const color = optionColor(prop, val.value);
    const dot = val.type === 'status' ? '<span class="pill-dot"></span>' : '';
    return `<span class="prop-pill pill-${escapeHtml(color)}">${dot}${escapeHtml(val.value)}</span>`;
  }
  if (val.type === 'multi_select') {
    return (val.value || [])
      .map((tag) => `<span class="prop-pill pill-${escapeHtml(optionColor(prop, tag))}">${escapeHtml(tag)}</span>`)
      .join(' ');
  }
  if (val.type === 'number') {
    const fmt = prop.property_type?.format;
    let txt = String(val.value);
    if (fmt === 'currency_usd') txt = `$${val.value}`;
    else if (fmt === 'percent') txt = `${val.value}%`;
    return `<span class="prop-pill pill-gray">${escapeHtml(txt)}</span>`;
  }
  if (val.type === 'date' && val.value?.start) {
    return `<span class="prop-pill pill-gray">📅 ${escapeHtml(val.value.start)}</span>`;
  }
  if (val.type === 'checkbox') {
    return val.value ? `<span class="prop-pill pill-green">✓ Done</span>` : '';
  }
  if (val.type === 'person' && val.value?.length) {
    return val.value.map((p) => `<span class="prop-pill pill-brown">👤 ${escapeHtml(p)}</span>`).join(' ');
  }
  if (prop.property_type?.type === 'formula') {
    return `<span class="formula-badge">ƒ ${escapeHtml(valueToPlain(val))}</span>`;
  }
  const plain = valueToPlain(val);
  return plain ? `<span style="font-size:12px;color:var(--text-secondary);">${escapeHtml(plain)}</span>` : '';
}

function valueToPlain(val) {
  if (!val || val.type === 'empty') return '';
  if (val.type === 'date') return val.value?.start || '';
  if (Array.isArray(val.value)) return val.value.join(', ');
  if (val.value === null || val.value === undefined) return '';
  return String(val.value);
}

async function createNewRow(db, initialProps, container, callbacks) {
  const titleProp = db.properties.find((p) => p.property_type.type === 'title')?.id || 'title';
  const props = { [titleProp]: { type: 'title', value: 'Untitled' }, ...initialProps };
  await dispatch('create_database_row', { database_id: db.id, properties: props, icon: { kind: 'emoji', emoji: '📄' } });
  await renderDatabaseEmbed(container, db.id, callbacks);
  callbacks.refreshSyncStatus?.();
}

async function updateRowCell(dbId, rowId, propId, value, container, callbacks, reRender = true) {
  await dispatch('update_database_row', {
    row_id: rowId,
    properties: { [propId]: value },
    position: null,
  });
  callbacks.refreshSyncStatus?.();
  if (reRender) {
    await renderDatabaseEmbed(container, dbId, callbacks);
  }
}

// =========================================================================
// 1. TABLE VIEW
// =========================================================================
function renderTableView(mount, result, container, callbacks) {
  const db = result.database;
  const props = db.properties;
  const scroll = document.createElement('div');
  scroll.className = 'db-table-scroll';

  const table = document.createElement('table');
  table.className = 'db-table';

  const thead = document.createElement('thead');
  const htr = document.createElement('tr');
  for (const p of props) {
    const th = document.createElement('th');
    th.textContent = `${propTypeGlyph(p.property_type.type)} ${p.name}`;
    if (p.width) th.style.minWidth = `${p.width}px`;
    htr.appendChild(th);
  }
  const delTh = document.createElement('th');
  delTh.style.width = '36px';
  htr.appendChild(delTh);
  thead.appendChild(htr);
  table.appendChild(thead);

  const tbody = document.createElement('tbody');
  for (const cr of result.rows) {
    const tr = document.createElement('tr');
    for (const p of props) {
      const td = document.createElement('td');
      const val = getEffectiveValue(cr, p.id);
      renderEditableCell(td, db, cr, p, val, container, callbacks);
      tr.appendChild(td);
    }
    const actTd = document.createElement('td');
    const delBtn = document.createElement('button');
    delBtn.className = 'icon-btn tiny';
    delBtn.title = 'Delete row';
    delBtn.textContent = '×';
    delBtn.onclick = async () => {
      await dispatch('delete_database_row', { row_id: cr.row.id });
      await renderDatabaseEmbed(container, db.id, callbacks);
    };
    actTd.appendChild(delBtn);
    tr.appendChild(actTd);
    tbody.appendChild(tr);
  }
  table.appendChild(tbody);

  // Footer Aggregations
  const tfoot = document.createElement('tfoot');
  const ftr = document.createElement('tr');
  for (const p of props) {
    const td = document.createElement('td');
    const aggVal = result.aggregations?.[p.id];
    const aggType = result.view?.aggregations?.[p.id];
    if (aggVal !== undefined && aggVal !== null) {
      td.textContent = `${(aggType || '').replace(/_/g, ' ')}: ${aggVal}`;
    } else if (p.property_type.type === 'title') {
      td.textContent = `Count ${result.total_count}`;
    }
    ftr.appendChild(td);
  }
  ftr.appendChild(document.createElement('td'));
  tfoot.appendChild(ftr);
  table.appendChild(tfoot);

  scroll.appendChild(table);
  mount.appendChild(scroll);

  const addBar = document.createElement('button');
  addBar.className = 'db-add-row-bar';
  addBar.textContent = '+ New item';
  addBar.onclick = () => createNewRow(db, {}, container, callbacks);
  mount.appendChild(addBar);
}

function renderEditableCell(td, db, cr, prop, val, container, callbacks) {
  const row = cr.row;
  const pt = prop.property_type.type;
  if (pt === 'title') {
    const wrap = document.createElement('div');
    wrap.className = 'cell-title-wrap';
    const inp = document.createElement('input');
    inp.className = 'cell-title-input';
    inp.value = valueToPlain(val);
    inp.placeholder = 'Untitled';
    inp.onchange = () => updateRowCell(db.id, row.id, prop.id, { type: 'title', value: inp.value }, container, callbacks, false);
    const openBtn = document.createElement('button');
    openBtn.className = 'row-open-btn';
    openBtn.textContent = 'OPEN';
    openBtn.onclick = () => callbacks.openRowPeek(db, cr);
    wrap.append(inp, openBtn);
    td.appendChild(wrap);
    return;
  }

  if (pt === 'status' || pt === 'select') {
    const opts = prop.property_type.options || [];
    const sel = document.createElement('select');
    sel.className = 'cell-inline-select';
    sel.innerHTML = `<option value="">—</option>` + opts.map((o) =>
      `<option value="${escapeHtml(o.name)}" ${val?.value === o.name ? 'selected' : ''}>${escapeHtml(o.name)}</option>`
    ).join('');
    sel.onchange = () => {
      const next = sel.value ? { type: pt, value: sel.value } : { type: pt, value: null };
      updateRowCell(db.id, row.id, prop.id, next, container, callbacks, true);
    };
    if (val?.value) {
      const badgeWrap = document.createElement('div');
      badgeWrap.style.cssText = 'position:relative;display:inline-flex;align-items:center;';
      badgeWrap.innerHTML = renderPropertyBadge(prop, val);
      sel.style.cssText = 'position:absolute;inset:0;opacity:0;cursor:pointer;width:100%;';
      badgeWrap.appendChild(sel);
      td.appendChild(badgeWrap);
    } else {
      td.appendChild(sel);
    }
    return;
  }

  if (pt === 'multi_select') {
    const current = Array.isArray(val?.value) ? val.value : [];
    const holder = document.createElement('div');
    holder.style.cssText = 'display:flex;flex-wrap:wrap;gap:4px;cursor:pointer;min-height:22px;align-items:center;';
    holder.innerHTML = current.length
      ? renderPropertyBadge(prop, val)
      : `<span style="color:var(--text-placeholder);font-size:12px;">Add tags…</span>`;
    holder.onclick = (e) => {
      openPopover(e.currentTarget, (pop) => {
        const opts = prop.property_type.options || [];
        pop.innerHTML = `<div class="menu-section-label">${escapeHtml(prop.name)}</div>`;
        for (const o of opts) {
          const active = current.includes(o.name);
          const item = document.createElement('button');
          item.className = 'menu-item';
          item.innerHTML = `<span>${active ? '☑' : '☐'}</span> <span class="prop-pill pill-${escapeHtml(o.color)}">${escapeHtml(o.name)}</span>`;
          item.onclick = async () => {
            const next = active ? current.filter((x) => x !== o.name) : [...current, o.name];
            closePopover();
            await updateRowCell(db.id, row.id, prop.id, { type: 'multi_select', value: next }, container, callbacks, true);
          };
          pop.appendChild(item);
        }
      });
    };
    td.appendChild(holder);
    return;
  }

  if (pt === 'checkbox') {
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = Boolean(val?.value);
    cb.style.cssText = 'width:16px;height:16px;accent-color:var(--accent);cursor:pointer;';
    cb.onchange = () => updateRowCell(db.id, row.id, prop.id, { type: 'checkbox', value: cb.checked }, container, callbacks, true);
    td.appendChild(cb);
    return;
  }

  if (pt === 'number') {
    const inp = document.createElement('input');
    inp.type = 'number';
    inp.step = 'any';
    inp.className = 'cell-inline-input';
    inp.value = val?.type === 'number' ? String(val.value) : '';
    inp.placeholder = '—';
    inp.onchange = () => {
      const n = parseFloat(inp.value);
      const next = Number.isNaN(n) ? { type: 'empty' } : { type: 'number', value: n };
      updateRowCell(db.id, row.id, prop.id, next, container, callbacks, true);
    };
    td.appendChild(inp);
    return;
  }

  if (pt === 'date') {
    const inp = document.createElement('input');
    inp.type = 'date';
    inp.className = 'cell-inline-input';
    inp.value = val?.value?.start || '';
    inp.onchange = () => {
      const next = inp.value ? { type: 'date', value: { start: inp.value, end: null } } : { type: 'empty' };
      updateRowCell(db.id, row.id, prop.id, next, container, callbacks, true);
    };
    td.appendChild(inp);
    return;
  }

  if (pt === 'person') {
    const inp = document.createElement('input');
    inp.className = 'cell-inline-input';
    inp.value = Array.isArray(val?.value) ? val.value.join(', ') : '';
    inp.placeholder = 'Assignee…';
    inp.onchange = () => {
      const list = inp.value.split(',').map((s) => s.trim()).filter(Boolean);
      updateRowCell(db.id, row.id, prop.id, { type: 'person', value: list }, container, callbacks, true);
    };
    td.appendChild(inp);
    return;
  }

  if (pt === 'formula' || pt === 'rollup' || pt === 'created_time' || pt === 'updated_time') {
    td.innerHTML = `<span class="formula-badge">${escapeHtml(valueToPlain(val) || '—')}</span>`;
    return;
  }

  // Generic text/url/email/phone
  const inp = document.createElement('input');
  inp.className = 'cell-inline-input';
  inp.value = valueToPlain(val);
  inp.placeholder = '—';
  inp.onchange = () => updateRowCell(db.id, row.id, prop.id, { type: pt === 'url' || pt === 'email' || pt === 'phone' ? pt : 'text', value: inp.value }, container, callbacks, false);
  td.appendChild(inp);
}

// =========================================================================
// 2. KANBAN BOARD VIEW (Drag & Drop across Status / Select columns!)
// =========================================================================
function renderBoardView(mount, result, container, callbacks) {
  const db = result.database;
  const groupPropId = result.view?.group_by
    || db.properties.find((p) => p.property_type.type === 'status' || p.property_type.type === 'select')?.id;
  const groupProp = db.properties.find((p) => p.id === groupPropId);
  const titleProp = db.properties.find((p) => p.property_type.type === 'title')?.id || 'title';

  if (!groupProp) {
    mount.innerHTML = `<div style="padding:20px;color:var(--text-muted);">Add a Status or Select property to use Kanban Board view.</div>`;
    return;
  }

  const columns = (groupProp.property_type.options || []).map((o) => ({ name: o.name, color: o.color }));
  columns.push({ name: '', color: 'gray', label: 'No ' + groupProp.name });

  const board = document.createElement('div');
  board.className = 'db-board';

  for (const col of columns) {
    const colRows = result.rows.filter((cr) => {
      const v = getEffectiveValue(cr, groupProp.id);
      const valName = v?.value || '';
      return valName === col.name;
    });
    if (col.name === '' && colRows.length === 0) continue;

    const colEl = document.createElement('div');
    colEl.className = 'board-column';
    colEl.innerHTML = `
      <div class="board-col-header">
        <div>
          <span class="prop-pill pill-${escapeHtml(col.color)}"><span class="pill-dot"></span>${escapeHtml(col.label || col.name)}</span>
          <span class="board-col-count">${colRows.length}</span>
        </div>
      </div>
    `;

    // Drag-and-drop dropzone
    colEl.addEventListener('dragover', (e) => {
      e.preventDefault();
      colEl.classList.add('drag-over');
    });
    colEl.addEventListener('dragleave', () => colEl.classList.remove('drag-over'));
    colEl.addEventListener('drop', async (e) => {
      e.preventDefault();
      colEl.classList.remove('drag-over');
      if (!draggedRowId) return;
      const pt = groupProp.property_type.type;
      const nextVal = col.name ? { type: pt, value: col.name } : { type: pt, value: null };
      const rid = draggedRowId;
      draggedRowId = null;
      await updateRowCell(db.id, rid, groupProp.id, nextVal, container, callbacks, true);
    });

    for (const cr of colRows) {
      const card = document.createElement('div');
      card.className = 'board-card';
      card.draggable = true;
      card.addEventListener('dragstart', (e) => {
        draggedRowId = cr.row.id;
        e.dataTransfer.effectAllowed = 'move';
      });
      card.onclick = () => callbacks.openRowPeek(db, cr);

      const titleText = valueToPlain(getEffectiveValue(cr, titleProp)) || 'Untitled';
      const propBadges = db.properties
        .filter((p) => p.id !== titleProp && p.id !== groupProp.id)
        .map((p) => renderPropertyBadge(p, getEffectiveValue(cr, p.id)))
        .filter(Boolean)
        .join('');

      card.innerHTML = `
        <div class="board-card-title">${escapeHtml(titleText)}</div>
        <div class="board-card-props">${propBadges}</div>
      `;
      colEl.appendChild(card);
    }

    const addBtn = document.createElement('button');
    addBtn.className = 'ghost-btn';
    addBtn.style.textAlign = 'left';
    addBtn.textContent = '+ New';
    addBtn.onclick = () => {
      const pt = groupProp.property_type.type;
      const init = col.name ? { [groupProp.id]: { type: pt, value: col.name } } : {};
      createNewRow(db, init, container, callbacks);
    };
    colEl.appendChild(addBtn);
    board.appendChild(colEl);
  }

  mount.appendChild(board);
}

// =========================================================================
// 3. CALENDAR VIEW
// =========================================================================
function renderCalendarView(mount, result, container, callbacks) {
  const db = result.database;
  const datePropId = result.view?.date_property || db.properties.find((p) => p.property_type.type === 'date')?.id;
  const titleProp = db.properties.find((p) => p.property_type.type === 'title')?.id || 'title';

  if (!datePropId) {
    mount.innerHTML = `<div style="padding:20px;color:var(--text-muted);">Add a Date property to use Calendar view.</div>`;
    return;
  }

  let cur = state.dbCalendarMonths.get(db.id);
  if (!cur) {
    // Center on month of first dated row if present, else current month
    const firstDate = result.rows.map((r) => getEffectiveValue(r, datePropId)?.value?.start).find(Boolean);
    const base = firstDate ? new Date(firstDate + 'T00:00:00') : new Date();
    cur = { year: base.getFullYear(), month: base.getMonth() };
    state.dbCalendarMonths.set(db.id, cur);
  }

  const wrap = document.createElement('div');
  wrap.className = 'db-calendar';

  const monthName = new Date(cur.year, cur.month, 1).toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
  const nav = document.createElement('div');
  nav.className = 'cal-nav';
  nav.innerHTML = `
    <div class="cal-month-label">${escapeHtml(monthName)}</div>
    <div style="display:flex;gap:4px;">
      <button class="btn btn-sm" data-cal="prev">‹</button>
      <button class="btn btn-sm" data-cal="today">Today</button>
      <button class="btn btn-sm" data-cal="next">›</button>
    </div>
  `;
  nav.querySelector('[data-cal="prev"]').onclick = () => {
    const d = new Date(cur.year, cur.month - 1, 1);
    state.dbCalendarMonths.set(db.id, { year: d.getFullYear(), month: d.getMonth() });
    renderDatabaseEmbed(container, db.id, callbacks);
  };
  nav.querySelector('[data-cal="today"]').onclick = () => {
    const d = new Date();
    state.dbCalendarMonths.set(db.id, { year: d.getFullYear(), month: d.getMonth() });
    renderDatabaseEmbed(container, db.id, callbacks);
  };
  nav.querySelector('[data-cal="next"]').onclick = () => {
    const d = new Date(cur.year, cur.month + 1, 1);
    state.dbCalendarMonths.set(db.id, { year: d.getFullYear(), month: d.getMonth() });
    renderDatabaseEmbed(container, db.id, callbacks);
  };
  wrap.appendChild(nav);

  const grid = document.createElement('div');
  grid.className = 'cal-grid';
  for (const dow of ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']) {
    const dEl = document.createElement('div');
    dEl.className = 'cal-dow';
    dEl.textContent = dow;
    grid.appendChild(dEl);
  }

  const firstDay = new Date(cur.year, cur.month, 1);
  const startOffset = firstDay.getDay();
  const startDate = new Date(cur.year, cur.month, 1 - startOffset);
  const todayStr = new Date().toISOString().slice(0, 10);

  for (let i = 0; i < 42; i++) {
    const cellDate = new Date(startDate.getFullYear(), startDate.getMonth(), startDate.getDate() + i);
    const iso = `${cellDate.getFullYear()}-${String(cellDate.getMonth() + 1).padStart(2, '0')}-${String(cellDate.getDate()).padStart(2, '0')}`;
    const other = cellDate.getMonth() !== cur.month;

    const cell = document.createElement('div');
    cell.className = `cal-cell ${other ? 'other-month' : ''}`;
    cell.innerHTML = `
      <div class="cal-day-header">
        <span class="cal-day-num ${iso === todayStr ? 'today' : ''}">${cellDate.getDate()}</span>
        <button class="icon-btn tiny cal-add-btn" title="Add on ${iso}">+</button>
      </div>
    `;
    cell.querySelector('.cal-add-btn').onclick = () => {
      createNewRow(db, { [datePropId]: { type: 'date', value: { start: iso, end: null } } }, container, callbacks);
    };

    const dayRows = result.rows.filter((cr) => getEffectiveValue(cr, datePropId)?.value?.start === iso);
    for (const cr of dayRows) {
      const chip = document.createElement('div');
      chip.className = 'cal-event-chip';
      chip.textContent = valueToPlain(getEffectiveValue(cr, titleProp)) || 'Untitled';
      chip.onclick = () => callbacks.openRowPeek(db, cr);
      cell.appendChild(chip);
    }

    grid.appendChild(cell);
  }

  wrap.appendChild(grid);
  mount.appendChild(wrap);
}

// =========================================================================
// 4. GALLERY VIEW
// =========================================================================
function renderGalleryView(mount, result, container, callbacks) {
  const db = result.database;
  const titleProp = db.properties.find((p) => p.property_type.type === 'title')?.id || 'title';
  const grid = document.createElement('div');
  grid.className = 'db-gallery';

  for (const cr of result.rows) {
    const card = document.createElement('div');
    card.className = 'gallery-card';
    card.onclick = () => callbacks.openRowPeek(db, cr);

    const titleText = valueToPlain(getEffectiveValue(cr, titleProp)) || 'Untitled';
    const badges = db.properties
      .filter((p) => p.id !== titleProp)
      .slice(0, 4)
      .map((p) => renderPropertyBadge(p, getEffectiveValue(cr, p.id)))
      .filter(Boolean)
      .join('');

    card.innerHTML = `
      <div class="gallery-preview">📄</div>
      <div class="gallery-body">
        <div class="board-card-title">${escapeHtml(titleText)}</div>
        <div class="board-card-props">${badges}</div>
      </div>
    `;
    grid.appendChild(card);
  }

  mount.appendChild(grid);
  const addBar = document.createElement('button');
  addBar.className = 'db-add-row-bar';
  addBar.textContent = '+ New card';
  addBar.onclick = () => createNewRow(db, {}, container, callbacks);
  mount.appendChild(addBar);
}

// =========================================================================
// 5. LIST VIEW
// =========================================================================
function renderListView(mount, result, container, callbacks) {
  const db = result.database;
  const titleProp = db.properties.find((p) => p.property_type.type === 'title')?.id || 'title';
  const list = document.createElement('div');
  list.className = 'db-list';

  for (const cr of result.rows) {
    const item = document.createElement('div');
    item.className = 'db-list-item';
    item.onclick = () => callbacks.openRowPeek(db, cr);

    const titleText = valueToPlain(getEffectiveValue(cr, titleProp)) || 'Untitled';
    const badges = db.properties
      .filter((p) => p.id !== titleProp)
      .map((p) => renderPropertyBadge(p, getEffectiveValue(cr, p.id)))
      .filter(Boolean)
      .join('');

    item.innerHTML = `
      <div class="db-list-title">📄 ${escapeHtml(titleText)}</div>
      <div class="db-list-pills">${badges}</div>
    `;
    list.appendChild(item);
  }

  mount.appendChild(list);
  const addBar = document.createElement('button');
  addBar.className = 'db-add-row-bar';
  addBar.textContent = '+ New item';
  addBar.onclick = () => createNewRow(db, {}, container, callbacks);
  mount.appendChild(addBar);
}

// =========================================================================
// FILTER, SORT & ADD PROPERTY POPOVERS
// =========================================================================
function openFilterPopover(anchorEl, db, container, callbacks) {
  openPopover(anchorEl, (pop) => {
    pop.style.minWidth = '280px';
    pop.innerHTML = `
      <div class="menu-section-label">Add Filter</div>
      <div style="padding:6px 8px;display:flex;flex-direction:column;gap:8px;">
        <select id="flt-prop" class="select-input">
          ${db.properties.map((p) => `<option value="${escapeHtml(p.id)}">${escapeHtml(p.name)}</option>`).join('')}
        </select>
        <select id="flt-op" class="select-input">
          <option value="contains">Contains</option>
          <option value="equals">Equals</option>
          <option value="not_equals">Not equals</option>
          <option value="greater_than">Greater than</option>
          <option value="less_than">Less than</option>
          <option value="is_empty">Is empty</option>
          <option value="is_not_empty">Is not empty</option>
        </select>
        <input id="flt-val" class="text-input" placeholder="Value…" />
        <button id="flt-apply" class="btn btn-primary btn-sm">Apply filter</button>
      </div>
    `;
    pop.querySelector('#flt-apply').onclick = () => {
      const propId = pop.querySelector('#flt-prop').value;
      const op = pop.querySelector('#flt-op').value;
      const rawVal = pop.querySelector('#flt-val').value;
      const existing = state.dbFilterDrafts.get(db.id) || { combinator: 'and', conditions: [] };
      existing.conditions.push({ property_id: propId, op, value: rawVal });
      state.dbFilterDrafts.set(db.id, existing);
      closePopover();
      renderDatabaseEmbed(container, db.id, callbacks);
    };
  }, true);
}

function openSortPopover(anchorEl, db, container, callbacks) {
  openPopover(anchorEl, (pop) => {
    pop.style.minWidth = '240px';
    pop.innerHTML = `
      <div class="menu-section-label">Add Sort</div>
      <div style="padding:6px 8px;display:flex;flex-direction:column;gap:8px;">
        <select id="srt-prop" class="select-input">
          ${db.properties.map((p) => `<option value="${escapeHtml(p.id)}">${escapeHtml(p.name)}</option>`).join('')}
        </select>
        <select id="srt-dir" class="select-input">
          <option value="asc">Ascending (A → Z / 0 → 9)</option>
          <option value="desc">Descending (Z → A / 9 → 0)</option>
        </select>
        <button id="srt-apply" class="btn btn-primary btn-sm">Apply sort</button>
      </div>
    `;
    pop.querySelector('#srt-apply').onclick = () => {
      const propId = pop.querySelector('#srt-prop').value;
      const dir = pop.querySelector('#srt-dir').value;
      const existing = state.dbSortDrafts.get(db.id) || [];
      existing.push({ property_id: propId, direction: dir });
      state.dbSortDrafts.set(db.id, existing);
      closePopover();
      renderDatabaseEmbed(container, db.id, callbacks);
    };
  }, true);
}

function openAddPropertyModal(db, container, callbacks) {
  openModal(`Add Column to "${db.title}"`, (body) => {
    body.innerHTML = `
      <div class="field-group">
        <label class="field-label">Property Name</label>
        <input id="new-prop-name" class="text-input" placeholder="e.g. Budget, Reviewer, Weighted Score" />
      </div>
      <div class="field-group">
        <label class="field-label">Property Type</label>
        <select id="new-prop-type" class="select-input">
          <option value="text">Text</option>
          <option value="number">Number</option>
          <option value="select">Select</option>
          <option value="multi_select">Multi-select</option>
          <option value="checkbox">Checkbox</option>
          <option value="date">Date</option>
          <option value="person">Person</option>
          <option value="url">URL</option>
          <option value="formula">Formula (Rust expression evaluator!)</option>
        </select>
      </div>
      <div class="field-group hidden" id="formula-expr-group">
        <label class="field-label">Formula Expression</label>
        <input id="new-prop-formula" class="text-input" placeholder='e.g. prop("Points") * 2  or  if(prop("Points") >= 8, "Big", "Small")' />
      </div>
      <div class="field-group hidden" id="select-opts-group">
        <label class="field-label">Options (comma-separated)</label>
        <input id="new-prop-opts" class="text-input" placeholder="Alpha, Beta, Launch" />
      </div>
      <div style="display:flex;justify-content:flex-end;gap:8px;margin-top:14px;">
        <button class="btn" id="cancel-prop-btn">Cancel</button>
        <button class="btn btn-primary" id="save-prop-btn">Add Column</button>
      </div>
    `;
    const typeSel = body.querySelector('#new-prop-type');
    typeSel.onchange = () => {
      body.querySelector('#formula-expr-group').classList.toggle('hidden', typeSel.value !== 'formula');
      body.querySelector('#select-opts-group').classList.toggle('hidden', typeSel.value !== 'select' && typeSel.value !== 'multi_select');
    };
    body.querySelector('#cancel-prop-btn').onclick = closeModal;
    body.querySelector('#save-prop-btn').onclick = async () => {
      const name = body.querySelector('#new-prop-name').value.trim();
      if (!name) return showToast('Enter a property name', 'error');
      const kind = typeSel.value;
      let property_type = { type: kind };
      if (kind === 'number') property_type = { type: 'number', format: 'plain' };
      if (kind === 'formula') {
        property_type = { type: 'formula', expression: body.querySelector('#new-prop-formula').value.trim() || '""' };
      }
      if (kind === 'select' || kind === 'multi_select') {
        const colors = ['blue', 'green', 'orange', 'purple', 'pink', 'yellow'];
        const opts = body.querySelector('#new-prop-opts').value.split(',').map((s) => s.trim()).filter(Boolean)
          .map((o, idx) => ({ id: o.toLowerCase().replace(/\s+/g, '_'), name: o, color: colors[idx % colors.length] }));
        property_type = { type: kind, options: opts };
      }
      const id = 'prop_' + name.toLowerCase().replace(/[^a-z0-9]+/g, '_') + '_' + Math.floor(Math.random() * 1000);
      const nextProps = [...db.properties, { id, name, property_type, width: 140, visible: true }];
      await dispatch('update_database', { database_id: db.id, patch: { properties: nextProps } });
      closeModal();
      showToast(`Added column "${name}"`, 'success');
      await renderDatabaseEmbed(container, db.id, callbacks);
    };
  });
}

function propTypeGlyph(t) {
  const map = {
    title: 'Aa',
    text: '≡',
    number: '#',
    select: '◉',
    multi_select: '☰',
    status: '◔',
    date: '📅',
    checkbox: '☑',
    url: '🔗',
    email: '@',
    phone: '☎',
    person: '👤',
    relation: '↗',
    rollup: '∑',
    formula: 'ƒ',
    created_time: '◷',
    updated_time: '◷',
  };
  return map[t] || '•';
}
