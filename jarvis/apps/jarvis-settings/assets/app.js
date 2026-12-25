/* Jarvis settings screen. No framework, no animation: polls /api/state and
   redraws only the sections whose data changed. */
(function () {
  'use strict';

  const $ = (id) => document.getElementById(id);
  const esc = (value) => String(value === null || value === undefined ? '' : value).replace(/[&<>"']/g, (ch) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'
  }[ch]));

  let S = null;
  const sig = {};
  let scan = null;
  let scanFolder = '';
  let settingsPopulated = false;
  let toastTimer = null;
  let refreshing = false;

  const dialog = {
    engineId: null,
    release: null,
    diskFree: 0,
    reserve: 0,
    selectedAsset: null,
    mode: 'idle', // idle | reload | download | done
    timer: null,
    loading: false
  };

  async function api(path, options) {
    const opts = options || {};
    const init = { method: opts.method || 'GET', headers: {} };
    if (opts.body !== undefined) {
      init.headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(opts.body);
    }
    const response = await fetch(path, init);
    let data = null;
    try { data = await response.json(); } catch (_) { /* not JSON */ }
    if (!response.ok) {
      throw new Error((data && data.error) || ('Request failed (' + response.status + ')'));
    }
    return data;
  }

  function gb(value) {
    const n = Number(value) || 0;
    return (Math.round(n * 10) / 10).toString();
  }

  function humanBytes(bytes) {
    const n = Number(bytes) || 0;
    if (n >= 1e9) return (n / 1e9).toFixed(2) + ' GB';
    if (n >= 1e6) return Math.round(n / 1e6) + ' MB';
    if (n >= 1e3) return Math.round(n / 1e3) + ' KB';
    return n + ' B';
  }

  function note(message, kind) {
    const banner = $('banner');
    banner.textContent = message;
    banner.className = 'banner' + (kind === 'error' ? ' error' : '');
    banner.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { banner.hidden = true; }, kind === 'error' ? 10000 : 6000);
  }

  function changed(key, value) {
    const text = JSON.stringify(value);
    if (sig[key] === text) return false;
    sig[key] = text;
    return true;
  }

  function setText(id, text) {
    const el = $(id);
    if (el && el.textContent !== text) el.textContent = text;
  }

  /* ---------- state refresh ---------- */

  async function refresh(showErrors) {
    if (refreshing) return;
    refreshing = true;
    try {
      S = await api('/api/state');
      render();
    } catch (error) {
      if (showErrors) note(error.message, 'error');
    } finally {
      refreshing = false;
    }
  }

  function render() {
    if (!S) return;
    renderMeta();
    renderBrain();
    renderEngines();
    renderFolder();
    renderStorage();
    renderEngine();
    if (scan) renderScan();
  }

  /* ---------- header / meta ---------- */

  function renderMeta() {
    const lines = [];
    lines.push('Settings file: ' + S.paths.settings_file);
    if (S.load_status.created) lines.push('Jarvis settings created.');
    if (S.load_status.migrated_keys > 0) {
      lines.push('Imported ' + S.load_status.migrated_keys + ' old value' + (S.load_status.migrated_keys === 1 ? '' : 's') + ' from LyfeOS settings (read-only).');
    }
    if (S.load_status.legacy_note) lines.push(S.load_status.legacy_note);
    lines.push('LyfeOS settings file: ' + (S.paths.legacy_lyfeos || 'not found'));
    const text = lines.join(' · ');
    if (changed('meta', text)) setText('settings-note', text);
    $('footer').textContent = 'Jarvis settings · saved in ' + S.paths.settings_file + ' · platform ' + S.platform.label + ' · engine log ' + S.paths.engine_log;
  }

  /* ---------- brain ---------- */

  function modelById(id) {
    return (S.models || []).find((model) => model.id === id) || null;
  }

  function slotState(model) {
    if (!model) return '<span class="pill danger">Not in the list</span>';
    const detected = model.detected;
    if (!detected) return '<span class="pill">Not in the models folder yet</span>';
    return '<span class="pill accent">Found: ' + esc(detected.name) + '</span><span class="hint">' + esc(detected.size_text) + (detected.imported ? ' · imported' : ' · models folder') + '</span>';
  }

  function renderBrain() {
    const main = modelById(S.brains.main);
    const bigger = modelById(S.brains.bigger);
    const slots = [
      { label: 'Main brain', pill: 'accent', id: 'main', model: main },
      { label: 'Bigger brain', pill: 'lilac', id: 'bigger', model: bigger }
    ];
    const slotsHtml = slots.map((slot) => (
      '<div class="slot">' +
        '<div class="label">' + esc(slot.label) + '</div>' +
        '<div class="name">' + esc(slot.model ? slot.model.name : 'None selected') + '</div>' +
        '<div class="hint">' + esc(slot.model ? (slot.model.maker + ' · ' + slot.model.params + ' · ' + slot.model.quant) : '') + '</div>' +
        '<div class="slot-state">' + slotState(slot.model) + '</div>' +
      '</div>'
    )).join('');
    if (changed('brain-slots', slotsHtml)) $('brain-slots').innerHTML = slotsHtml;

    const modelsHtml = S.models.map((model) => {
      const selected = model.selected;
      const tagClass = model.slot === 'bigger' ? 'lilac' : 'accent';
      const tag = model.tag ? '<span class="pill ' + tagClass + '">' + esc(model.tag) + '</span>' : '';
      const detected = model.detected
        ? '<p class="detected found">Found: ' + esc(model.detected.name) + ' (' + esc(model.detected.size_text) + ')' + (model.detected.imported ? ' · imported' : ' · models folder') + '<br><code>' + esc(model.detected.path) + '</code></p>'
        : '<p class="detected">No matching .gguf file found yet. Use the Model checker to add one.</p>';
      const mainBtnClass = selected === 'main' ? 'btn primary' : 'btn secondary';
      const biggerBtnClass = selected === 'bigger' ? 'btn primary' : 'btn secondary';
      const chips = [
        'Size ' + model.size_text,
        'RAM ~' + gb(model.ram_gb) + ' GB',
        'VRAM ~' + gb(model.vram_gb) + ' GB',
        model.params + ' parameters',
        'Quant ' + model.quant,
        'Licence: ' + model.license
      ].map((chip) => '<span class="chip">' + esc(chip) + '</span>').join('');
      return (
        '<article class="card model-card' + (selected ? ' selected' : '') + '">' +
          '<div>' +
            '<div class="model-title"><h3>' + esc(model.name) + '</h3>' + tag + '</div>' +
            '<div class="model-meta">' + esc(model.maker) + '</div>' +
            '<p class="model-summary">' + esc(model.summary) + '</p>' +
            '<div class="chips">' + chips + '</div>' +
            detected +
            '<p class="model-source"><a href="' + esc(model.source_url) + '" target="_blank" rel="noreferrer">Model page</a> <span class="hint">(opens in your browser)</span></p>' +
          '</div>' +
          '<div class="model-actions">' +
            '<button type="button" class="' + mainBtnClass + '" data-action="brain" data-slot="main" data-model="' + esc(model.id) + '"' + (selected === 'main' ? ' aria-pressed="true"' : '') + '>' + (selected === 'main' ? 'Main brain ✓' : 'Use as main') + '</button>' +
            '<button type="button" class="' + biggerBtnClass + '" data-action="brain" data-slot="bigger" data-model="' + esc(model.id) + '"' + (selected === 'bigger' ? ' aria-pressed="true"' : '') + '>' + (selected === 'bigger' ? 'Bigger brain ✓' : 'Use as bigger') + '</button>' +
          '</div>' +
        '</article>'
      );
    }).join('');
    if (changed('models', modelsHtml)) $('model-list').innerHTML = modelsHtml;
  }

  /* ---------- engines ---------- */

  function jobLine(job) {
    if (!job) return '';
    if (job.phase === 'downloading') return 'Downloading ' + job.asset_name + ' — ' + Math.round(job.percent) + '% (' + humanBytes(job.bytes) + ' of ' + humanBytes(job.total) + ')';
    if (job.phase === 'verifying') return 'Checking size and SHA-256…';
    if (job.phase === 'extracting') return 'Unpacking ' + job.asset_name + '…';
    return '';
  }

  function renderEngines() {
    const enginesHtml = S.engines.map((engine) => {
      const installed = engine.installed;
      const job = engine.download;
      const rolePill = engine.managed_headless ? 'accent' : '';
      let stateLine = '';
      let actionHtml = '';
      let progressHtml = '';
      let clickable = '';

      if (installed) {
        stateLine = '<div class="engine-meta"><span class="pill accent">Installed</span> ' +
          (installed.version ? ' version <strong>' + esc(installed.version) + '</strong> · ' : ' ') +
          '<code>' + esc(installed.path) + '</code></div>';
        if (installed.in_models_folder) {
          actionHtml = '<button type="button" class="btn danger" data-action="engine-remove" data-engine="' + esc(engine.id) + '">Remove</button>';
        } else {
          actionHtml = '<span class="hint">Installed outside Jarvis\'s models folder. Remove it with its own installer.</span>';
        }
      } else {
        stateLine = '<div class="engine-meta"><span class="pill">Not installed</span> Press this card or Download to see the latest GitHub release.</div>';
        clickable = ' clickable';
        actionHtml = '<button type="button" class="btn primary" data-action="engine-open" data-engine="' + esc(engine.id) + '">' + (job && job.phase === 'error' ? 'Retry download…' : 'Download…') + '</button>';
      }
      if (job) {
        const line = jobLine(job);
        if (line) {
          progressHtml = '<div class="engine-progress">' + esc(line) + '</div>';
        } else if (job.phase === 'error') {
          progressHtml = '<div class="engine-progress failed">Last download failed: ' + esc(job.message) + '</div>';
        } else if (job.phase === 'done' && !installed) {
          progressHtml = '<div class="engine-progress">' + esc(job.message) + '</div>';
        }
      }
      const cardAction = installed ? '' : ' data-action="engine-open" data-engine="' + esc(engine.id) + '"';
      return (
        '<article class="card engine-card' + clickable + '"' + cardAction + '>' +
          '<div class="engine-head">' +
            '<div class="grow">' +
              '<div class="model-title"><h3>' + esc(engine.name) + '</h3><span class="pill ' + rolePill + '">' + esc(engine.role) + '</span>' +
              (engine.managed_headless ? '<span class="pill ok">Headless start/stop</span>' : '') + '</div>' +
              '<p class="engine-desc">' + esc(engine.summary) + '</p>' +
              stateLine +
              progressHtml +
              '<p class="hint engine-note">' + esc(engine.note) + '</p>' +
            '</div>' +
            '<div class="engine-actions">' + actionHtml + '</div>' +
          '</div>' +
        '</article>'
      );
    }).join('');
    if (changed('engines', enginesHtml)) $('engine-list').innerHTML = enginesHtml;
  }

  /* ---------- models folder ---------- */

  function renderFolder() {
    const folder = S.models_folder;
    if (changed('models-dir', folder.path)) setText('models-dir', folder.path);
    const noteText = folder.exists
      ? (folder.scanned_files > 0
          ? folder.note + ' Engines live in the engines subfolder; downloads in progress live in downloads.'
          : 'No .gguf model files in this folder yet. Use the Model checker to import one, or download an engine above.')
      : 'This folder does not exist yet. Jarvis creates it on the first engine download, or press Change folder.';
    if (changed('folder-note', noteText)) setText('folder-note', noteText);

    let folderHtml;
    if (!folder.findings.length) {
      folderHtml = '<p class="empty">No .gguf model files in the models folder.</p>';
    } else {
      folderHtml = folder.findings.map((finding) => {
        const status = finding.ok
          ? '<span class="pill ok">Header OK</span>' + (finding.already_imported ? ' <span class="pill lilac">Imported</span>' : '')
          : '<span class="pill danger">Problem</span>';
        const details = finding.ok
          ? finding.format + ' · ' + (finding.tensor_count || 0) + ' tensors · ' + (finding.metadata_count || 0) + ' metadata entries · ' + finding.size_text
          : finding.size_text + ' · ' + finding.problem;
        return (
          '<div class="model-row">' +
            '<div class="grow">' +
              '<div class="name">' + esc(finding.name) + '</div>' +
              '<div class="details">' + status + ' ' + esc(details) + '</div>' +
              '<div class="details"><code>' + esc(finding.path) + '</code></div>' +
            '</div>' +
            '<div class="actions">' +
              '<button type="button" class="btn danger" data-action="remove-model" data-path="' + esc(finding.path) + '" data-name="' + esc(finding.name) + '" data-size="' + esc(finding.size_text) + '">Remove</button>' +
            '</div>' +
          '</div>'
        );
      }).join('');
    }
    if (changed('folder-models', folderHtml)) $('folder-models').innerHTML = folderHtml;

    const outside = (S.imported_models || []).filter((model) => !model.in_models_folder);
    let importedHtml;
    if (!outside.length) {
      importedHtml = '<p class="empty">No models imported from other folders. Use the Model checker to scan a folder and add one.</p>';
    } else {
      importedHtml = outside.map((model) => (
        '<div class="model-row">' +
          '<div class="grow">' +
            '<div class="name">' + esc(model.name) + '</div>' +
            '<div class="details">' + esc(model.format) + ' · ' + esc(model.size_text) + ' · imported from ' + esc(model.added_from) + (model.exists ? '' : ' · <strong>file is missing now</strong>') + '</div>' +
            '<div class="details"><code>' + esc(model.path) + '</code></div>' +
          '</div>' +
          '<div class="actions">' +
            '<span class="hint">The file stays where it is.</span>' +
            '<button type="button" class="btn secondary" data-action="forget-model" data-path="' + esc(model.path) + '" data-name="' + esc(model.name) + '">Forget</button>' +
          '</div>' +
        '</div>'
      )).join('');
    }
    if (changed('imported-models', importedHtml)) $('imported-models').innerHTML = importedHtml;
  }

  /* ---------- storage ---------- */

  function renderStorage() {
    const st = S.storage;
    setText('free-big', st.available_text);
    setText('storage-total', 'of ' + st.total_text + ' on this disk');
    const stats = [
      { k: 'Free space', v: st.available_text, s: 'available on the disk' },
      { k: 'Jarvis uses', v: st.jarvis_text, s: 'models folder total' },
      { k: 'Models', v: st.models_text, s: 'model files' },
      { k: 'Engines', v: st.engines_text, s: 'downloaded engines' },
      { k: 'Downloads', v: st.downloads_text, s: 'partial files' }
    ];
    const html = stats.map((stat) => (
      '<div class="stat"><div class="k">' + esc(stat.k) + '</div><div class="v">' + esc(stat.v) + '</div><div class="s">' + esc(stat.s) + '</div></div>'
    )).join('') + '<div class="stat" style="grid-column:1/-1"><div class="k">Models folder</div><div class="s"><code>' + esc(st.path) + '</code>' + (st.exists ? '' : ' (does not exist yet)') + '</div></div>';
    if (changed('storage', html)) $('storage-grid').innerHTML = html;
  }

  /* ---------- headless engine ---------- */

  function renderEngine() {
    const engine = S.engine;
    const running = engine.state === 'running';
    const failed = engine.state === 'failed';
    const pill = $('engine-state-pill');
    pill.textContent = running ? 'Running' : (failed ? 'Failed' : 'Stopped');
    pill.className = 'pill' + (running ? ' accent' : (failed ? ' danger' : ''));
    setText('engine-pid', engine.pid ? 'PID ' + engine.pid : '');
    $('engine-start-btn').disabled = running;
    $('engine-stop-btn').disabled = !running;

    const errorBox = $('engine-error');
    if (engine.error) {
      errorBox.hidden = false;
      errorBox.textContent = engine.error + ' Last log lines are below.';
    } else {
      errorBox.hidden = true;
    }

    const facts = [
      ['Engine', engine.binary || 'Not started yet. Start needs llama.cpp installed.'],
      ['Model', engine.model || 'Uses the main brain model file when started.'],
      ['Endpoint', engine.endpoint || ('http://127.0.0.1:' + (S.settings.engine.port || 9931) + '/v1 (when running)')],
      ['GPU', engine.gpu_device ? engine.gpu_device + ' (--gpu-layers 99)' : 'Processor (--device none)'],
      ['API key file', engine.api_key_file || S.paths.api_key_file],
      ['Settings file', S.paths.settings_file]
    ];
    const factsHtml = facts.map((fact) => '<div><dt>' + esc(fact[0]) + '</dt><dd>' + esc(fact[1]) + '</dd></div>').join('');
    if (changed('engine-facts', factsHtml)) $('engine-facts').innerHTML = factsHtml;

    const log = $('engine-log');
    const logText = (engine.log_tail && engine.log_tail.length) ? engine.log_tail.join('\n') : 'No log lines yet.';
    if (changed('engine-log', logText)) {
      const atBottom = log.scrollTop + log.clientHeight >= log.scrollHeight - 8;
      log.textContent = logText;
      if (atBottom) log.scrollTop = log.scrollHeight;
    }
    setText('log-file', engine.log_file ? engine.log_file : '');

    if (!settingsPopulated && S.settings && S.settings.engine) {
      settingsPopulated = true;
      $('eng-port').value = S.settings.engine.port;
      $('eng-context').value = S.settings.engine.context_tokens;
      $('eng-threads').value = S.settings.engine.threads === null ? '' : S.settings.engine.threads;
      $('eng-gpu').value = S.settings.engine.gpu_device || '';
    }
  }

  /* ---------- model checker ---------- */

  async function scanFolderNow(folder) {
    const text = String(folder || '').trim();
    if (!text) {
      note('Enter a folder to scan.', 'error');
      return;
    }
    try {
      scan = await api('/api/scan', { method: 'POST', body: { folder: text } });
      scanFolder = scan.folder;
      $('scan-folder').value = text;
      renderScan();
    } catch (error) {
      scan = null;
      $('scan-results').innerHTML = '';
      $('scan-actions').hidden = true;
      setText('scan-summary', '');
      note(error.message, 'error');
    }
  }

  function addableFindings() {
    if (!scan) return [];
    return scan.findings.filter((finding) => finding.ok && !finding.already_imported && !finding.in_models_folder);
  }

  function renderScan() {
    if (!scan) return;
    setText('scan-summary', scan.note);
    const addable = addableFindings();
    $('scan-actions').hidden = addable.length === 0;
    $('add-all-btn').textContent = 'Add all valid (' + addable.length + ')';

    const html = scan.findings.map((finding) => {
      let pill;
      let action = '';
      if (!finding.ok) {
        pill = '<span class="pill danger">Problem</span>';
      } else if (finding.already_imported) {
        pill = '<span class="pill lilac">Added</span>';
      } else if (finding.in_models_folder) {
        pill = '<span class="pill ok">In models folder</span>';
      } else {
        pill = '<span class="pill accent">Ready</span>';
        action = '<button type="button" class="btn primary" data-action="scan-add" data-path="' + esc(finding.path) + '">Add</button>';
      }
      const details = finding.ok
        ? finding.format + ' · ' + (finding.tensor_count || 0) + ' tensors · ' + (finding.metadata_count || 0) + ' metadata entries · ' + finding.size_text + ' · header OK'
        : finding.size_text + ' · ' + finding.problem;
      return (
        '<div class="finding">' +
          '<div class="grow">' +
            '<div class="name">' + esc(finding.name) + '</div>' +
            '<div class="details">' + pill + ' ' + esc(details) + '</div>' +
            '<div class="details"><code>' + esc(finding.path) + '</code></div>' +
          '</div>' +
          '<div class="actions">' + action + '</div>' +
        '</div>'
      );
    }).join('');
    if (changed('scan-results', html)) $('scan-results').innerHTML = html;
  }

  async function addPaths(paths) {
    if (!scan || !paths.length) return;
    try {
      const result = await api('/api/import', { method: 'POST', body: { folder: scanFolder, paths: paths } });
      note(result.message || ('Added ' + result.count + ' model(s).'));
      await refresh(true);
      await scanFolderNow(scanFolder);
    } catch (error) {
      note(error.message, 'error');
    }
  }

  /* ---------- engine download dialog ---------- */

  function findEngine(id) {
    return (S.engines || []).find((engine) => engine.id === id) || null;
  }

  function currentJob(id) {
    return (S.downloads || []).find((job) => job.engine_id === id) || null;
  }

  function stopJobPolling() {
    if (dialog.timer) {
      clearInterval(dialog.timer);
      dialog.timer = null;
    }
  }

  function resetDialog() {
    stopJobPolling();
    dialog.release = null;
    dialog.selectedAsset = null;
    dialog.mode = 'idle';
    dialog.loading = false;
    dialog.diskFree = 0;
    dialog.reserve = S ? S.reserve_bytes : 0;
    $('dlg-loading').hidden = true;
    $('dlg-error').hidden = true;
    $('dlg-body').hidden = true;
    $('dlg-progress').hidden = true;
    $('dlg-job-error').hidden = true;
    $('dlg-variant-row').hidden = true;
    $('dlg-go').disabled = true;
    $('dlg-go').textContent = 'Download';
    $('dlg-cancel').textContent = 'Cancel';
    $('dlg-phase').textContent = '';
    $('dlg-bar').style.width = '0%';
  }

  function openEngineDialog(engineId) {
    const engine = findEngine(engineId);
    if (!engine) return;
    if (engine.installed) return; // installed engines show Remove, not a download pop-up
    resetDialog();
    dialog.engineId = engineId;
    dialog.reserve = S ? S.reserve_bytes : 0;
    $('dlg-title').textContent = 'Download ' + engine.name;
    $('dlg-role').textContent = engine.role + ' · source: latest GitHub release of ' + engine.repo;
    const dlg = $('engine-dialog');
    if (!dlg.open) dlg.showModal();
    loadEngineRelease();
  }

  async function loadEngineRelease() {
    resetDialog();
    dialog.loading = true;
    $('dlg-loading').hidden = false;
    $('dlg-loading').textContent = 'Checking the latest GitHub release…';
    try {
      const data = await api('/api/engines/' + encodeURIComponent(dialog.engineId) + '/release');
      dialog.loading = false;
      dialog.release = data.release;
      dialog.diskFree = data.disk_free_bytes;
      dialog.reserve = data.reserve_bytes;
      dialog.selectedAsset = data.release.variants[0].asset_name;
      $('dlg-loading').hidden = true;
      $('dlg-body').hidden = false;
      const job = currentJob(dialog.engineId);
      if (job && job.phase === 'error') {
        showJob(job);
        renderDialogRelease();
        setDialogButton('Retry', 'download', diskAllowsSelected());
      } else if (job && (job.phase === 'downloading' || job.phase === 'verifying' || job.phase === 'extracting')) {
        renderDialogRelease();
        showJob(job);
        setDialogButton('Downloading…', 'idle', false);
        startJobPolling();
      } else {
        renderDialogRelease();
        setDialogButton('Download', 'download', diskAllowsSelected());
      }
    } catch (error) {
      dialog.loading = false;
      $('dlg-loading').hidden = true;
      $('dlg-error').hidden = false;
      $('dlg-error').textContent = error.message;
      setDialogButton('Try again', 'reload', true);
    }
  }

  function selectedVariant() {
    if (!dialog.release) return null;
    return dialog.release.variants.find((variant) => variant.asset_name === dialog.selectedAsset) || dialog.release.variants[0] || null;
  }

  function diskAllowsSelected() {
    const variant = selectedVariant();
    if (!variant) return false;
    return dialog.diskFree >= variant.size + dialog.reserve;
  }

  function setDialogButton(text, mode, enabled) {
    dialog.mode = mode;
    const button = $('dlg-go');
    button.textContent = text;
    button.disabled = !enabled;
  }

  function renderDialogRelease() {
    const release = dialog.release;
    const variant = selectedVariant();
    if (!release || !variant) return;
    $('dlg-title').textContent = 'Download ' + release.engine_name;
    $('dlg-role').textContent = release.engine_role + ' · latest GitHub release with a file for ' + S.platform.label;
    setText('dlg-engine', release.engine_name + ' (' + release.repo + ')');
    setText('dlg-version', release.tag + (release.release_name && release.release_name !== release.tag ? ' — ' + release.release_name : '') + (release.published_at ? ' · published ' + release.published_at.slice(0, 10) : ''));
    const link = $('dlg-source');
    link.href = release.source_url;
    link.textContent = release.source_url;
    setText('dlg-file', variant.asset_name);
    setText('dlg-size', humanBytes(variant.size) + ' (' + variant.size.toLocaleString() + ' bytes)' + (variant.recommended ? ' · recommended build' : ''));

    const variantRow = $('dlg-variant-row');
    if (release.variants.length > 1) {
      variantRow.hidden = false;
      const select = $('dlg-variant');
      select.innerHTML = release.variants.map((item) => '<option value="' + esc(item.asset_name) + '">' + esc(item.label + ' — ' + humanBytes(item.size)) + '</option>').join('');
      select.value = dialog.selectedAsset;
    } else {
      variantRow.hidden = true;
    }

    const disk = $('dlg-disk');
    const needed = variant.size + dialog.reserve;
    if (dialog.diskFree >= needed) {
      disk.className = 'disk-ok';
      disk.textContent = humanBytes(dialog.diskFree) + ' free — enough. Needs ' + humanBytes(variant.size) + ' plus ' + humanBytes(dialog.reserve) + ' kept free.';
    } else {
      disk.className = 'disk-bad';
      disk.textContent = 'Not enough free disk space: ' + humanBytes(dialog.diskFree) + ' free, but this needs ' + humanBytes(variant.size) + ' plus ' + humanBytes(dialog.reserve) + ' kept free. Free up space, then press Retry.';
    }
    setText('dlg-note', release.note + ' After downloading, Jarvis checks the size and SHA-256 from GitHub. If the file is broken it is removed so you can retry.');
  }

  function showJob(job) {
    $('dlg-progress').hidden = false;
    const percent = Math.max(0, Math.min(100, Number(job.percent) || 0));
    $('dlg-bar').style.width = percent.toFixed(1) + '%';
    $('dlg-phase').textContent = job.message || '';
    const errorBox = $('dlg-job-error');
    if (job.phase === 'error') {
      errorBox.hidden = false;
      errorBox.textContent = job.broken_file_removed
        ? 'The broken file was removed. Press Retry to download it again.'
        : 'Press Retry to try again.';
    } else {
      errorBox.hidden = true;
    }
  }

  function startJobPolling() {
    stopJobPolling();
    dialog.timer = setInterval(pollJob, 400);
    pollJob();
  }

  async function pollJob() {
    if (!dialog.engineId) return;
    try {
      const data = await api('/api/downloads');
      const jobs = (data && data.jobs) || [];
      const job = jobs.find((item) => item.engine_id === dialog.engineId);
      if (!job) return;
      $('dlg-progress').hidden = false;
      showJob(job);
      $('dlg-cancel').textContent = job.active ? 'Close' : 'Cancel';
      if (job.phase === 'done') {
        stopJobPolling();
        setDialogButton('Done', 'done', true);
        note(job.message);
        await refresh(true);
      } else if (job.phase === 'error') {
        stopJobPolling();
        setDialogButton('Retry', 'download', diskAllowsSelected());
        await refresh(true);
      } else {
        setDialogButton(job.phase === 'downloading' ? 'Downloading…' : 'Working…', 'idle', false);
      }
    } catch (_) {
      /* next poll retries */
    }
  }

  async function startDownload() {
    const variant = selectedVariant();
    if (!variant) return;
    if (!diskAllowsSelected()) {
      $('dlg-error').hidden = false;
      $('dlg-error').textContent = 'Not enough free disk space. Free some space first.';
      return;
    }
    setDialogButton('Starting…', 'idle', false);
    $('dlg-error').hidden = true;
    $('dlg-job-error').hidden = true;
    try {
      await api('/api/engines/' + encodeURIComponent(dialog.engineId) + '/download', {
        method: 'POST',
        body: { asset_name: dialog.selectedAsset }
      });
      $('dlg-progress').hidden = false;
      $('dlg-phase').textContent = 'Starting download…';
      $('dlg-cancel').textContent = 'Close';
      startJobPolling();
      refresh(true);
    } catch (error) {
      $('dlg-error').hidden = false;
      $('dlg-error').textContent = error.message;
      setDialogButton('Retry', 'download', true);
    }
  }

  function onDialogButton() {
    if (dialog.mode === 'reload') {
      loadEngineRelease();
    } else if (dialog.mode === 'download') {
      startDownload();
    } else if (dialog.mode === 'done') {
      $('engine-dialog').close();
    }
  }

  /* ---------- delegated clicks and forms ---------- */

  document.addEventListener('click', async (event) => {
    const target = event.target.closest('[data-action]');
    if (!target) return;
    const action = target.dataset.action;

    if (action === 'brain') {
      try {
        await api('/api/brain', { method: 'POST', body: { slot: target.dataset.slot, model: target.dataset.model } });
        await refresh(true);
      } catch (error) { note(error.message, 'error'); }
    } else if (action === 'engine-open') {
      openEngineDialog(target.dataset.engine);
    } else if (action === 'engine-remove') {
      event.stopPropagation();
      const engine = findEngine(target.dataset.engine);
      if (!engine || !engine.installed) return;
      if (!engine.installed.in_models_folder) {
        note('This engine is installed outside Jarvis\'s models folder. Remove it with its own installer.', 'error');
        return;
      }
      const root = engine.installed.path;
      if (!window.confirm('Remove ' + engine.name + ' from Jarvis\'s models folder?\n\n' + root + '\n\nThis frees space. You can download it again later.')) return;
      try {
        await api('/api/engines/' + encodeURIComponent(engine.id) + '/remove', { method: 'POST' });
        note(engine.name + ' removed from the models folder.');
        await refresh(true);
      } catch (error) { note(error.message, 'error'); }
    } else if (action === 'remove-model') {
      const path = target.dataset.path;
      if (!window.confirm('Remove ' + (target.dataset.name || 'this model') + ' (' + (target.dataset.size || '') + ') from disk?\n\n' + path + '\n\nThis frees space.')) return;
      try {
        const result = await api('/api/models/remove', { method: 'POST', body: { path: path } });
        note('Removed ' + (target.dataset.name || 'the model') + '. Freed ' + result.freed_text + '.');
        await refresh(true);
      } catch (error) { note(error.message, 'error'); }
    } else if (action === 'forget-model') {
      const path = target.dataset.path;
      if (!window.confirm('Forget ' + (target.dataset.name || 'this model') + '?\n\nThe file stays where it is:\n' + path)) return;
      try {
        await api('/api/import/remove', { method: 'POST', body: { path: path } });
        note('Forgot ' + (target.dataset.name || 'the model') + '. The file was not deleted.');
        await refresh(true);
      } catch (error) { note(error.message, 'error'); }
    } else if (action === 'scan-add') {
      addPaths([target.dataset.path]);
    } else if (action === 'scan-add-all') {
      addPaths(addableFindings().map((finding) => finding.path));
    }
  });

  $('theme-select').addEventListener('change', (event) => {
    const theme = event.target.value;
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem('jarvis-theme', theme); } catch (_) { /* private mode */ }
  });

  document.querySelectorAll('.nav-link').forEach((link) => {
    link.addEventListener('click', () => {
      document.querySelectorAll('.nav-link').forEach((other) => other.classList.remove('active'));
      link.classList.add('active');
    });
  });

  $('change-folder-btn').addEventListener('click', () => {
    const form = $('change-folder-form');
    form.hidden = !form.hidden;
    if (!form.hidden) {
      $('folder-input').value = S ? S.models_folder.path : '';
      $('folder-input').focus();
    }
  });
  $('cancel-folder-btn').addEventListener('click', () => { $('change-folder-form').hidden = true; });
  $('change-folder-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const path = $('folder-input').value.trim();
    if (!path) { note('Enter a full folder path.', 'error'); return; }
    try {
      await api('/api/models-dir', { method: 'POST', body: { path: path } });
      $('change-folder-form').hidden = true;
      note('Models folder changed to ' + path + '. Existing files were not moved.');
      await refresh(true);
    } catch (error) { note(error.message, 'error'); }
  });
  $('refresh-btn').addEventListener('click', async () => {
    await refresh(true);
    note('Refreshed.');
  });

  $('scan-form').addEventListener('submit', (event) => {
    event.preventDefault();
    scanFolderNow($('scan-folder').value);
  });
  $('scan-models-btn').addEventListener('click', () => {
    if (S) scanFolderNow(S.models_folder.path);
  });

  $('engine-start-btn').addEventListener('click', async () => {
    try {
      await api('/api/engine/start', { method: 'POST' });
      note('Engine start requested. The log below shows what happens.');
    } catch (error) {
      note(error.message, 'error');
    }
    await refresh(true);
  });
  $('engine-stop-btn').addEventListener('click', async () => {
    try {
      await api('/api/engine/stop', { method: 'POST' });
      note('Engine stopped.');
    } catch (error) {
      note(error.message, 'error');
    }
    await refresh(true);
  });
  $('engine-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const port = parseInt($('eng-port').value, 10);
    const context = parseInt($('eng-context').value, 10);
    const threadsRaw = $('eng-threads').value.trim();
    const gpuRaw = $('eng-gpu').value.trim();
    const body = {
      port: port,
      context_tokens: context,
      threads: threadsRaw === '' ? null : parseInt(threadsRaw, 10),
      gpu_device: gpuRaw === '' ? null : gpuRaw
    };
    try {
      const result = await api('/api/engine/settings', { method: 'POST', body: body });
      note(result.message || 'Engine settings saved.');
      await refresh(true);
    } catch (error) { note(error.message, 'error'); }
  });

  $('dlg-go').addEventListener('click', onDialogButton);
  $('dlg-close').addEventListener('click', () => $('engine-dialog').close());
  $('dlg-cancel').addEventListener('click', () => $('engine-dialog').close());
  $('engine-dialog').addEventListener('close', () => { stopJobPolling(); });
  $('dlg-variant').addEventListener('change', (event) => {
    dialog.selectedAsset = event.target.value;
    renderDialogRelease();
    const job = dialog.engineId ? currentJob(dialog.engineId) : null;
    if (!job || job.phase !== 'error') setDialogButton('Download', 'download', diskAllowsSelected());
    else setDialogButton('Retry', 'download', diskAllowsSelected());
  });

  /* ---------- start ---------- */

  const themeSelect = $('theme-select');
  const savedTheme = document.documentElement.dataset.theme || 'light';
  themeSelect.value = savedTheme;

  refresh(true);
  setInterval(() => refresh(false), 1500);
})();
