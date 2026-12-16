import { dispatch, dispatchWithoutSaveFlush } from './api.js';
import { flushEditorSaves, listEditorDrafts, recoverEditorDrafts, recoverEditorDraft, discardEditorDraft } from './editor.js';
import { state, openModal, escapeHtml, showToast, confirmDialog, promptDialog, messageDialog } from './state.js';

const local = (operation) => dispatch('local', { operation });
const localRead = (operation) => dispatchWithoutSaveFlush('local', { operation });
const nativeInvoke = (command, args) => window.__TAURI__.core.invoke(command, args);

function download(blob, name) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export async function openLocalSettings(callbacks) {
  const workspaceId = state.activeWorkspace?.id;
  if (!workspaceId) return;
  let tab = 'storage';
  let before = null;
  openModal('Local workspace', (body) => {
    const run = (action) => async () => {
      try { await action(); } catch (error) { showToast(error instanceof Error ? error.message : String(error), 'error'); }
    };
    async function render() {
      body.innerHTML = `
        <div style="display:flex;gap:8px;flex-wrap:wrap;margin-bottom:16px">
          ${['storage', 'history', 'reminders', 'webhooks'].map((name) =>
            `<button class="btn ${tab === name ? 'btn-primary' : ''}" data-tab="${name}">${name[0].toUpperCase() + name.slice(1)}</button>`).join('')}
        </div><div id="local-panel"></div>`;
      body.querySelectorAll('[data-tab]').forEach((button) => {
        button.onclick = run(async () => { tab = button.dataset.tab; before = null; await render(); });
      });
      const panel = body.querySelector('#local-panel');
      if (tab === 'storage') {
        const status = await localRead({ action: 'status' });
        panel.innerHTML = `
          <p>Everything is saved on this computer. No account or internet connection is required.</p>
          <p>${status.versions} retained versions · ${(status.size_bytes / 1048576).toFixed(1)} MiB</p>
          <p>History and attachments grow without automatic cleanup. Keep free disk space available and maintain a separate backup.</p>
          <p>Save a complete <code>.notra</code> backup anywhere on disk, including a OneDrive or iCloud folder.
          Cloud file copying is managed by your provider; it is not live multi-device editing.</p>
          <p>Backups include all workspaces, attachments and history. Webhook keys stay in the OS credential store; restored webhooks are disabled.</p>
          ${window.__TAURI__ ? `<label><input type="checkbox" id="backup-encrypt" ${localStorage.getItem('notra_encrypt_backups') === 'false' ? '' : 'checked'}> Encrypt saved backups with a passphrase</label>
          <p role="note"><strong>Device protection required:</strong> Notra encrypts exported backups only. The live workspace, drafts, temporary backup files and pre-restore safety copies are not encrypted by Notra. Enable BitLocker or Device Encryption on Windows, or FileVault on macOS, and use a protected device account.</p>
          <p>Keep the backup passphrase safe: it cannot be recovered.</p>`
          : '<p>Browser/server backups are not encrypted. Use the desktop app for encrypted backups.</p>'}
          <div style="display:flex;gap:8px;flex-wrap:wrap">
            <button class="btn btn-primary" id="backup-save">Save backup</button>
            <button class="btn" id="backup-open">Restore backup</button>
            <button class="btn" id="draft-recover">Recover pending edits (${listEditorDrafts().length})</button>
            <button class="btn" id="draft-export">Export pending edits</button>
            <button class="btn" id="save-retry">Retry pending saves</button>
          </div><div id="draft-list"></div>`;
        const encryption = panel.querySelector('#backup-encrypt');
        if (encryption) encryption.onchange = () => localStorage.setItem('notra_encrypt_backups', String(encryption.checked));
        panel.querySelector('#backup-save').onclick = run(async () => {
          await flushEditorSaves();
          if (window.__TAURI__) {
            let password = null;
            if (encryption.checked) {
              password = await promptDialog('Choose a strong backup passphrase. If you lose it, this backup cannot be recovered.', '', { title: 'Encrypt backup', secret: true });
              if (password === null) return;
              if (!password) throw new Error('Enter a backup passphrase');
              const confirmation = await promptDialog('Enter the backup passphrase again.', '', { title: 'Confirm passphrase', secret: true });
              if (confirmation === null) return;
              if (password !== confirmation) throw new Error('The passphrases do not match');
            } else if (!await confirmDialog('Save an unencrypted backup? Anyone who can read the file can read its contents.')) {
              return;
            }
            const result = await nativeInvoke('save_backup', { password });
            password = null;
            if (result) showToast('Backup saved to disk', 'success');
          } else {
            const response = await fetch('/api/v1/backup');
            if (!response.ok) throw new Error(await response.text());
            download(await response.blob(), `notra-${new Date().toISOString().replaceAll(':', '-')}.notra`);
          }
        });
        panel.querySelector('#backup-open').onclick = run(async () => {
          if (!await confirmDialog('Replace ALL local workspaces with a backup? A recovery copy will be saved first. Pending edits from this database will not be replayed into the restored database.')) return;
          await flushEditorSaves();
          if (window.__TAURI__) {
            const selected = await nativeInvoke('choose_restore_backup');
            if (!selected) return;
            let password = null;
            if (selected.encrypted) {
              password = await promptDialog('Enter the passphrase for this backup.', '', { title: 'Unlock backup', secret: true });
              if (password === null) return;
            }
            const recovery = await nativeInvoke('restore_backup', { path: selected.path, password });
            password = null;
            await messageDialog(`Restored. The previous database is preserved at:\n${recovery}`);
            location.reload();
          } else {
            const input = document.createElement('input');
            input.type = 'file';
            input.accept = '.notra';
            input.onchange = run(async () => {
              const file = input.files[0];
              if (!file) return;
              const response = await fetch('/api/v1/backup', {
                method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: file,
              });
              if (!response.ok) throw new Error(await response.text());
              const result = await response.json();
              if (!result.ok) throw new Error(result.error);
              await messageDialog(`Restored. Recovery file:\n${result.data.recovery_file}`);
              location.reload();
            });
            input.click();
          }
        });
        panel.querySelector('#draft-recover').onclick = run(async () => {
          await recoverEditorDrafts();
          await callbacks.refreshWorkspace();
          await callbacks.reloadCurrentPage();
          await render();
        });
        panel.querySelector('#draft-export').onclick = run(async () => {
          download(new Blob([JSON.stringify(listEditorDrafts(), null, 2)], { type: 'application/json' }), 'notra-pending-edits.json');
        });
        panel.querySelector('#save-retry').onclick = run(async () => {
          await flushEditorSaves();
          showToast('All pending saves completed', 'success');
          await render();
        });
        for (const draft of listEditorDrafts()) {
          const card = document.createElement('details');
          card.className = 'snapshot-card';
          const label = document.createElement('summary');
          label.textContent = draft.error || `Pending ${draft.command.cmd}: ${draft.command.args.page_id || draft.command.args.block_id}`;
          const preview = document.createElement('pre');
          preview.style.cssText = 'white-space:pre-wrap;max-height:240px;overflow:auto';
          preview.textContent = draft.raw || JSON.stringify(draft.command, null, 2);
          const recover = document.createElement('button');
          recover.className = 'btn';
          recover.textContent = 'Recover this draft';
          recover.disabled = Boolean(draft.error);
          recover.onclick = run(async () => {
            if (!await confirmDialog('Replace the matching current fields with this draft? Other session drafts will remain.')) return;
            await recoverEditorDraft(draft.key);
            await callbacks.refreshWorkspace();
            await callbacks.reloadCurrentPage();
            await render();
          });
          const discard = document.createElement('button');
          discard.className = 'btn';
          discard.textContent = 'Discard recovery copy';
          discard.onclick = run(async () => {
            if (!await confirmDialog('Permanently discard this recovery copy? This does not undo current editor edits. Export it first if you need a copy.')) return;
            discardEditorDraft(draft.key);
            await render();
          });
          card.append(label, preview, recover, discard);
          panel.querySelector('#draft-list').appendChild(card);
        }
      } else if (tab === 'history') {
        const revisions = await localRead({ action: 'history', workspace_id: workspaceId, before, limit: 50 });
        panel.innerHTML = '<p>Automatic versions are kept until you explicitly delete them. Restore applies the selected entity; restore a deleted parent before its children.</p>';
        for (const revision of revisions) {
          const card = document.createElement('div');
          card.className = 'snapshot-card';
          card.innerHTML = `<p>#${revision.id} · ${escapeHtml(revision.entity_type)} · ${escapeHtml(revision.operation)}
            · ${escapeHtml(new Date(revision.created_at).toLocaleString())}</p>
            <code>${escapeHtml(revision.entity_id)}</code>
            <div style="display:flex;gap:8px;margin-top:8px">
              <button class="btn" data-action="preview">Preview</button>
              <button class="btn" data-action="restore">Restore</button>
              <button class="btn" data-action="delete">Delete version</button>
            </div><pre style="white-space:pre-wrap;max-height:240px;overflow:auto" hidden></pre>`;
          card.querySelector('[data-action="preview"]').onclick = run(async () => {
            const value = await localRead({ action: 'revision', id: revision.id });
            const preview = card.querySelector('pre');
            preview.textContent = JSON.stringify(value.data_json ? JSON.parse(value.data_json) : value, null, 2);
            preview.hidden = !preview.hidden;
          });
          card.querySelector('[data-action="restore"]').onclick = run(async () => {
            if (!await confirmDialog(`Restore ${revision.entity_type} to version #${revision.id}? The current saved version remains in history.`)) return;
            await local({ action: 'restore_revision', id: revision.id });
            await callbacks.refreshWorkspace();
            await callbacks.reloadCurrentPage();
            showToast('Version restored', 'success');
            await render();
          });
          card.querySelector('[data-action="delete"]').onclick = run(async () => {
            if (!await confirmDialog(`Permanently delete version #${revision.id}? This cannot be undone without a backup.`)) return;
            await local({ action: 'delete_revision', id: revision.id });
            await render();
          });
          panel.appendChild(card);
        }
        if (revisions.length === 50) {
          const next = document.createElement('button');
          next.className = 'btn';
          next.textContent = 'Older versions';
          next.onclick = run(async () => { before = revisions.at(-1).id; await render(); });
          panel.appendChild(next);
        }
      } else if (tab === 'reminders') {
        const reminders = await localRead({ action: 'list_reminders', workspace_id: workspaceId });
        let editingReminder = null;
        panel.innerHTML = `<p>Reminders are local. Enable the desktop background helper for notifications while Notra is closed.
          Delivery may be delayed during sleep, power-off or when OS notifications are blocked. Missed reminders are processed on startup.</p>
          <button class="btn" id="reminder-background">Enable closed-app reminders</button>
          <button class="btn" id="reminder-background-disable">Disable closed-app reminders</button>
          <button class="btn" id="reminder-test">Test notification</button>
          <div class="field-group"><label>Title</label><input class="text-input" id="reminder-title" maxlength="500"></div>
          <div class="field-group"><label>Due (local time)</label><input class="text-input" id="reminder-due" type="datetime-local"></div>
          <div class="field-group"><label>Repeat every N minutes (blank for once)</label><input class="text-input" id="reminder-repeat" type="number" min="1"></div>
          <button class="btn btn-primary" id="reminder-add">Add reminder for current page</button>
          <button class="btn hidden" id="reminder-cancel">Cancel edit</button><div id="reminder-list"></div>`;
        panel.querySelector('#reminder-background').onclick = run(async () => {
          if (!window.__TAURI__) throw new Error('Closed-app reminders require the Notra desktop app.');
          await nativeInvoke('install_reminder_worker');
          showToast('Background reminders enabled for this login', 'success');
        });
        panel.querySelector('#reminder-background-disable').onclick = run(async () => {
          if (!window.__TAURI__) throw new Error('Closed-app reminders require the Notra desktop app.');
          await nativeInvoke('uninstall_reminder_worker');
          showToast('Closed-app reminder helper removed; reminders still work while the app is open.', 'success');
        });
        panel.querySelector('#reminder-test').onclick = run(async () => {
          if (!window.__TAURI__) throw new Error('Use the desktop app to test native notifications.');
          await nativeInvoke('test_notification');
          showToast('Test submitted to the OS. If nothing appears, check system notification permissions.');
        });
        panel.querySelector('#reminder-cancel').onclick = run(render);
        panel.querySelector('#reminder-add').onclick = run(async () => {
          const due = new Date(panel.querySelector('#reminder-due').value);
          if (Number.isNaN(due.getTime())) throw new Error('Choose a due date and time');
          const repeat = panel.querySelector('#reminder-repeat').value;
          await local({ action: 'save_reminder', id: editingReminder?.id || null, workspace_id: workspaceId, page_id: editingReminder ? editingReminder.page_id : state.currentPageId,
            title: panel.querySelector('#reminder-title').value, due_at: due.toISOString(), repeat_minutes: repeat ? Number(repeat) : null });
          await render();
        });
        for (const reminder of reminders) {
          const card = document.createElement('div');
          card.className = 'snapshot-card';
          card.textContent = `${reminder.title} · ${new Date(reminder.due_at * 1000).toLocaleString()}${reminder.delivered_at ? ' · sent to OS' : ''}${reminder.last_missed_at ? ' · missed reminder recovered' : ''}${reminder.last_error ? ` · ${reminder.last_error}` : ''}`;
          const edit = document.createElement('button');
          edit.className = 'btn';
          edit.textContent = 'Edit';
          edit.onclick = () => {
            editingReminder = reminder;
            panel.querySelector('#reminder-title').value = reminder.title;
            const due = new Date(reminder.due_at * 1000);
            panel.querySelector('#reminder-due').value = new Date(due.getTime() - due.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
            panel.querySelector('#reminder-repeat').value = reminder.repeat_minutes ?? '';
            panel.querySelector('#reminder-add').textContent = 'Save reminder';
            panel.querySelector('#reminder-cancel').classList.remove('hidden');
          };
          const remove = document.createElement('button');
          remove.className = 'btn';
          remove.textContent = 'Remove';
          remove.onclick = run(async () => { await local({ action: 'delete_reminder', id: reminder.id }); await render(); });
          card.append(edit, remove);
          panel.querySelector('#reminder-list').appendChild(card);
        }
      } else {
        const hooks = await localRead({ action: 'list_webhooks', workspace_id: workspaceId });
        panel.innerHTML = `<p>Opt-in outgoing workspace events. Events queue durably while offline and retry with backoff.
          Delivery is at least once; deduplicate by event ID. Signing keys live in your OS credential store, not backups.</p>
          <input class="text-input" type="url" id="webhook-url" placeholder="https://your-service.example/events">
          <button class="btn btn-primary" id="webhook-add">Enable new webhook</button><div id="webhook-list"></div>`;
        panel.querySelector('#webhook-add').onclick = run(async () => {
          const result = await local({ action: 'save_webhook', id: null, workspace_id: workspaceId, url: panel.querySelector('#webhook-url').value, enabled: true });
          if (result.signing_secret) await promptDialog('Store this signing secret at your receiving endpoint. It will not be shown again.', result.signing_secret);
          await render();
        });
        for (const hook of hooks) {
          const card = document.createElement('div');
          card.className = 'snapshot-card';
          card.innerHTML = `<p>${escapeHtml(hook.url)} · ${hook.enabled ? 'enabled' : 'disabled'} · ${hook.pending} pending</p>
            <p>${escapeHtml(hook.last_error || '')}</p>
            <button class="btn" data-action="toggle">${hook.enabled ? 'Disable' : 'Enable'}</button>
            <button class="btn" data-action="retry">Retry</button>
            <button class="btn" data-action="delete">Delete</button>`;
          card.querySelector('[data-action="toggle"]').onclick = run(async () => {
            const result = await local({ action: 'save_webhook', id: hook.id, workspace_id: workspaceId, url: hook.url, enabled: !hook.enabled });
            if (result.signing_secret) await promptDialog('Store this new signing secret at your receiving endpoint. It will not be shown again.', result.signing_secret);
            await render();
          });
          card.querySelector('[data-action="retry"]').onclick = run(async () => { await local({ action: 'retry_webhook', id: hook.id }); await render(); });
          card.querySelector('[data-action="delete"]').onclick = run(async () => { await local({ action: 'delete_webhook', id: hook.id }); await render(); });
          panel.querySelector('#webhook-list').appendChild(card);
        }
      }
    }
    render().catch((error) => showToast(error.message, 'error'));
  }, { wide: true });
}
