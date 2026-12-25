/* Jarvis settings screen. No framework, no animation: polls /api/state and
   redraws only the sections whose data changed. */
(function () {
  'use strict';

  const $ = (id) => document.getElementById(id);
  const esc = (value) => String(value === null || value === undefined ? '' : value).replace(/[&<>"']/g, (ch) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'
  }[ch]));

  let S = null;
  let M = null;
  const sig = {};
  let scan = null;
  let scanFolder = '';
  let settingsPopulated = false;
  let otherSettingsPopulated = false;
  let monitorSettingsPopulated = false;
  let startupPopulated = false;
  let updateCheckBusy = false;
  const openLogs = {};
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

  const setup = {
    open: false,
    step: 'picker', // picker | progress | done
    selected: null,
    started: false,
    finished: false,
    failed: false,
    model: null,
    engineInstalled: false,
    modelReady: false,
    runId: 0,
    running: false
  };
  let echoSaving = false;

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
      try {
        M = await api('/api/monitor');
        renderMonitor();
      } catch (_) {
        /* the next poll retries */
      }
    } catch (error) {
      if (showErrors) note(error.message, 'error');
    } finally {
      refreshing = false;
    }
  }

  function render() {
    if (!S) return;
    renderMeta();
    renderEcho();
    setupOnState();
    renderBrain();
    renderEngines();
    populateOtherSettings();
    renderFolder();
    renderStorage();
    renderEngine();
    renderStartup();
    renderAbout();
    renderModelDownloads();
    if (scan) renderScan();
  }

  function populateOtherSettings() {
    if (otherSettingsPopulated || !S.settings) return;
    if (!S.settings.strata || !S.settings.magnitude) return;
    otherSettingsPopulated = true;
    $('strata-port').value = S.settings.strata.port;
    $('strata-profile').value = S.settings.strata.profile || '';
    $('magnitude-port').value = S.settings.magnitude.port;
  }

  /* ---------- header / meta ---------- */

  /* ---------- Start-up ---------- */

  function renderStartup() {
    if (!S || !S.startup) return;
    const toggle = $('startup-enabled');
    if (!toggle) return;
    const on = !!S.startup.enabled;
    if (!startupPopulated) {
      toggle.checked = on;
      startupPopulated = true;
    } else if (document.activeElement !== toggle) {
      toggle.checked = on;
    }
    const pill = $('startup-pill');
    if (pill) {
      setText('startup-pill', on ? 'On' : 'Off');
      pill.className = 'pill' + (on ? ' accent' : '');
    }
    setText('startup-entry', S.startup.entry || '');
    setText('startup-note', on
      ? 'Jarvis starts when you sign in.'
      : 'Jarvis does not start with the desktop.');
  }

  async function onStartupToggle() {
    const toggle = $('startup-enabled');
    const wanted = toggle.checked;
    toggle.disabled = true;
    try {
      const result = await api('/api/startup', { method: 'POST', body: { enabled: wanted } });
      startupPopulated = false;
      note(result.message || 'Start-up setting saved.');
      await refresh(true);
    } catch (error) {
      toggle.checked = S && S.startup ? !!S.startup.enabled : !wanted;
      note(error.message, 'error');
    } finally {
      toggle.disabled = false;
    }
  }

  /* ---------- About and updates ---------- */

  function renderAbout() {
    const about = S && S.about;
    if (!about) return;
    setText('about-version', about.version || '');
    setText('about-commit', about.commit || '');
    setText('about-engine', about.engine || '');
    setText('about-model', about.model || '');
    setText('about-settings', about.settings_file || '');
    setText('about-models', about.models_dir || '');
    setText('about-startup', about.startup_entry || (S.startup ? S.startup.entry : '') || '');
  }

  async function checkForUpdates() {
    if (updateCheckBusy) return;
    updateCheckBusy = true;
    const button = $('about-update-btn');
    const result = $('about-update-result');
    const noteLine = $('about-update-note');
    const linkRow = $('about-update-link-row');
    const link = $('about-update-link');
    button.disabled = true;
    result.hidden = true;
    linkRow.hidden = true;
    noteLine.textContent = 'Checking the latest GitHub release…';
    try {
      const info = await api('/api/updates/check', { method: 'POST' });
      noteLine.textContent = info.note || '';
      if (info.update_available && info.download_url) {
        link.href = info.download_url;
        link.textContent = 'Download ' + info.latest_tag + ' from GitHub';
        linkRow.hidden = false;
      }
    } catch (error) {
      noteLine.textContent = '';
      result.textContent = error.message;
      result.hidden = false;
    } finally {
      button.disabled = false;
      updateCheckBusy = false;
    }
  }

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

  function engineProcessHtml(engine, process) {
    if (!engine.start_supported || !process) return '';
    const state = process.state || 'stopped';
    const running = state === 'running';
    const failed = state === 'failed';
    const pill = '<span class="pill ' + (running ? 'accent' : (failed ? 'danger' : '')) + '">' + (running ? 'Running' : (failed ? 'Failed' : 'Stopped')) + '</span>';
    const pid = process.pid ? '<span class="hint">PID ' + esc(process.pid) + '</span>' : '';
    const endpoint = process.endpoint ? '<div class="engine-meta"><span class="mono">' + esc(process.endpoint) + '</span></div>' : '';
    const error = process.error ? '<p class="alert">' + esc(process.error) + ' Last log lines are below.</p>' : '';
    const logText = (process.log_tail && process.log_tail.length) ? process.log_tail.join('\n') : 'No log lines yet.';
    const open = openLogs[engine.id] ? ' open' : '';
    return (
      '<div class="engine-process">' +
        '<div class="engine-state">' + pill + pid + '</div>' +
        '<div class="btn-row">' +
          '<button type="button" class="btn primary" data-action="engine-start" data-engine="' + esc(engine.id) + '"' + (running ? ' disabled' : '') + '>Start</button>' +
          '<button type="button" class="btn danger" data-action="engine-stop" data-engine="' + esc(engine.id) + '"' + (running ? '' : ' disabled') + '>Stop</button>' +
        '</div>' +
      '</div>' +
      endpoint + error +
      '<details class="engine-log-details" data-log-engine="' + esc(engine.id) + '"' + open + '>' +
        '<summary>Log <span class="hint mono">' + esc(process.log_file || '') + '</span></summary>' +
        '<pre class="log engine-card-log" tabindex="0">' + esc(logText) + '</pre>' +
      '</details>'
    );
  }

  function renderEngines() {
    const enginesHtml = S.engines.map((engine) => {
      const installed = engine.installed;
      const job = engine.download;
      const rolePill = engine.managed_headless ? 'accent' : '';
      let stateLine = '';
      let actionHtml = '';
      let progressHtml = '';
      let processHtml = '';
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
        processHtml = engineProcessHtml(engine, engine.process);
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
              processHtml +
              '<p class="hint engine-note">' + esc(engine.note) + '</p>' +
            '</div>' +
            '<div class="engine-actions">' + actionHtml + '</div>' +
          '</div>' +
        '</article>'
      );
    }).join('');
    if (changed('engines', enginesHtml)) {
      $('engine-list').innerHTML = enginesHtml;
      $('engine-list').querySelectorAll('.engine-card-log').forEach((pre) => { pre.scrollTop = pre.scrollHeight; });
    }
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

  /* ---------- live monitor ---------- */

  function setBig(id, text, muted) {
    const el = $(id);
    if (el.textContent !== text) el.textContent = text;
    el.className = 'mon-big' + (muted ? ' muted' : '');
  }

  function setBar(id, percentUsed, warnAt) {
    const bar = $(id);
    const pct = Math.max(0, Math.min(100, Number(percentUsed) || 0));
    bar.style.width = pct.toFixed(1) + '%';
    bar.className = 'mon-fill' + (pct >= warnAt ? ' warn' : '');
  }

  function pctText(value) {
    return (Math.round((Number(value) || 0) * 10) / 10).toFixed(1) + '%';
  }

  function renderMonitor() {
    if (!M) return;
    const thresholds = M.thresholds || { vram_warn_percent: 90, context_warn_percent: 85 };
    const warnBox = $('monitor-warnings');
    const warnings = M.warnings || [];
    if (warnings.length) {
      warnBox.hidden = false;
      const warnHtml = warnings.map((line) => '<p>' + esc(line) + '</p>').join('');
      if (changed('mon-warnings', warnHtml)) warnBox.innerHTML = warnHtml;
    } else {
      warnBox.hidden = true;
    }

    const c = M.context || {};
    if (c.reported) {
      setBig('mon-context-big', Number(c.left_tokens).toLocaleString() + ' tokens left', false);
      setBar('mon-context-bar', c.percent_used, thresholds.context_warn_percent);
      setText('mon-context-sub', Number(c.used_tokens).toLocaleString() + ' of ' + Number(c.total_tokens).toLocaleString() + ' tokens used (' + pctText(c.percent_used) + ')');
    } else {
      setBig('mon-context-big', 'Not reported', true);
      setBar('mon-context-bar', 0, 101);
      let sub = '';
      if (c.model) sub = 'Model: ' + c.model;
      else if (c.engine_name) sub = c.engine_name;
      if (c.total_tokens) sub += (sub ? ' · ' : '') + 'Context limit ' + Number(c.total_tokens).toLocaleString() + ' tokens';
      setText('mon-context-sub', sub);
    }
    setText('mon-context-note', c.note || '');

    const v = M.vram || {};
    if (v.reported) {
      setBig('mon-vram-big', humanBytes(v.used_bytes) + ' / ' + humanBytes(v.total_bytes), false);
      setBar('mon-vram-bar', v.percent_used, thresholds.vram_warn_percent);
      setText('mon-vram-sub', (v.gpu_name ? v.gpu_name + ' · ' : '') + pctText(v.percent_used) + ' used');
    } else {
      setBig('mon-vram-big', 'Not reported', true);
      setBar('mon-vram-bar', 0, 101);
      setText('mon-vram-sub', v.total_bytes ? humanBytes(v.total_bytes) + ' total VRAM' : (v.gpu_name || ''));
    }
    setText('mon-vram-note', v.note || '');

    const pw = M.power || {};
    if (pw.reported) {
      setBig('mon-power-big', (Math.round((Number(pw.watts) || 0) * 10) / 10).toFixed(1) + ' W', false);
      setText('mon-power-sub', 'Live power draw');
    } else {
      setBig('mon-power-big', 'Not reported', true);
      setText('mon-power-sub', 'No power reading from this PC');
    }
    setText('mon-power-note', pw.note || '');

    const ram = M.ram || {};
    if (ram.reported) {
      setBig('mon-ram-big', humanBytes(ram.used_bytes) + ' / ' + humanBytes(ram.total_bytes), false);
      setBar('mon-ram-bar', ram.percent_used, 101);
      setText('mon-ram-sub', pctText(ram.percent_used) + ' used');
    } else {
      setBig('mon-ram-big', 'Not reported', true);
      setBar('mon-ram-bar', 0, 101);
      setText('mon-ram-sub', '');
    }
    setText('mon-ram-note', ram.note || '');

    const running = M.running_engines || [];
    const runningNames = running.map((e) => e.name + (e.pid ? ' (PID ' + e.pid + ')' : ''));
    setText('mon-model-name', M.loaded_model || (running.length ? 'Model not reported' : 'No model loaded'));
    setText('mon-model-sub', running.length ? 'Running: ' + runningNames.join(', ') : 'No Jarvis engine is running');
    setText('mon-model-note', M.loaded_engine
      ? 'Model reported by ' + M.loaded_engine + '.'
      : (running.length ? (c.note || '') : 'Start an engine in Engines to load a model.'));

    $('monitor-unload-btn').disabled = running.length === 0;
    setText('mon-unload-note', running.length
      ? 'Stops ' + running.map((e) => e.name).join(', ') + ' and frees its memory before you play.'
      : 'No model is loaded. Start an engine in Engines first.');

    if (!monitorSettingsPopulated) {
      monitorSettingsPopulated = true;
      $('mon-vram-mark').value = thresholds.vram_warn_percent;
      $('mon-context-mark').value = thresholds.context_warn_percent;
    }
    setText('monitor-sources',
      'Context: ' + (c.reported ? 'read from llama-server /props and /slots' : 'from the running engine when it reports it') +
      '. VRAM total: the shared Windows GPU sensor package used by resource-engine; VRAM used: Windows GPU Process Memory counters for the running Jarvis engine. RAM: Windows physical memory or Linux /proc/meminfo. Power: nvidia-smi or a Linux hwmon sensor when present. No value is estimated.');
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

  /* ---------- model downloads ---------- */

  function renderModelDownloads() {
    if (!S) return;
    const free = Number(S.storage && S.storage.available_bytes) || 0;
    const reserve = Number(S.reserve_bytes) || 0;
    const html = (S.models || []).map((model) => {
      const dl = model.download;
      if (!dl) {
        return (
          '<div class="model-row download-row"><div class="grow">' +
            '<div class="name">' + esc(model.name) + '</div>' +
            '<div class="details">No stable direct download for this model.</div>' +
          '</div></div>'
        );
      }
      const job = model.download_job;
      const needed = Number(dl.size_bytes) + reserve;
      const enough = free >= needed;
      const found = model.detected;
      const importedOutside = !!(found && found.in_models_folder === false);
      const active = job && (job.phase === 'downloading' || job.phase === 'verifying' || job.phase === 'extracting' || job.phase === 'cancelling');
      const selected = model.selected === 'main' ? 'Main brain' : (model.selected === 'bigger' ? 'Bigger brain' : '');
      const selectedPill = selected
        ? ' <span class="pill ' + (model.selected === 'bigger' ? 'lilac' : 'accent') + '">' + esc(selected) + '</span>'
        : '';
      const foundPill = found
        ? ' <span class="pill ok">Found: ' + esc(found.name) + '</span>'
        : '';
      const diskLine = enough
        ? '<span class="disk-ok">Disk OK</span> ' + humanBytes(free) + ' free — needs ' + esc(model.size_text) + ' plus ' + humanBytes(reserve) + ' kept free.'
        : '<span class="disk-bad">Not enough disk space</span> ' + humanBytes(free) + ' free — needs ' + esc(model.size_text) + ' plus ' + humanBytes(reserve) + ' kept free. Free up space first.';
      let progressHtml = '';
      if (job) {
        let line = '';
        if (job.phase === 'downloading') line = 'Downloading ' + job.asset_name + ' — ' + Math.round(job.percent) + '% (' + humanBytes(job.bytes) + ' of ' + humanBytes(job.total) + ')';
        else if (job.phase === 'cancelling') line = 'Cancelling download…';
        else if (job.phase === 'verifying') line = 'Checking size and SHA-256…';
        else if (job.phase === 'extracting') line = 'Saving ' + job.asset_name + ' to the models folder…';
        if (line) {
          progressHtml = '<div class="engine-progress">' + esc(line) + '</div>' +
            '<div class="progress"><div class="bar" style="width:' + Math.max(0, Math.min(100, Number(job.percent) || 0)).toFixed(1) + '%"></div></div>';
        } else if (job.phase === 'error') {
          progressHtml = '<div class="engine-progress failed">Download failed: ' + esc(job.message) + '</div>';
        } else if (job.phase === 'cancelled') {
          progressHtml = '<div class="engine-progress failed">' + esc(job.message) + '</div>';
        } else if (job.phase === 'done') {
          progressHtml = '<div class="engine-progress">' + esc(job.message) + '</div>';
        }
      }
      let button;
      if (active) {
        button = '<button type="button" class="btn primary" disabled>' + (job.phase === 'cancelling' ? 'Cancelling…' : 'Downloading…') + '</button>';
        if (job.phase !== 'cancelling') {
          button += ' <button type="button" class="btn ghost" data-action="model-download-cancel" data-model="' + esc(model.id) + '">Cancel</button>';
        }
      } else if (importedOutside) {
        button = '<button type="button" class="btn secondary" disabled>Already in the list</button><span class="hint">Imported from <code>' + esc(found.path) + '</code>. Forget it in the Model checker first to download a copy into the models folder.</span>';
      } else if (!enough) {
        button = '<button type="button" class="btn primary" disabled>Download</button>';
      } else {
        const retry = job && (job.phase === 'error' || job.phase === 'cancelled');
        button = '<button type="button" class="btn ' + (retry ? 'primary' : 'secondary') + '" data-action="model-download" data-model="' + esc(model.id) + '">' + (retry ? 'Retry download' : (found ? 'Download again' : 'Download')) + '</button>';
      }
      const sha = dl.sha256
        ? 'SHA-256 <code class="sha">' + esc(dl.sha256) + '</code> — checked after download.'
        : 'The source publishes no SHA-256 for this file; Jarvis checks the size only.';
      return (
        '<div class="model-row download-row">' +
          '<div class="grow">' +
            '<div class="name">' + esc(model.name) + selectedPill + foundPill + '</div>' +
            '<div class="details">' + esc(model.quant) + ' · ' + esc(model.size_text) + ' (' + Number(dl.size_bytes).toLocaleString() + ' bytes) · RAM ~' + gb(model.ram_gb) + ' GB · VRAM ~' + gb(model.vram_gb) + ' GB · ' + esc(model.license) + '</div>' +
            '<div class="details">File <code>' + esc(dl.file) + '</code> in <code>' + esc(dl.repo) + '</code> · <a href="' + esc(dl.url) + '" target="_blank" rel="noreferrer">Hugging Face file</a></div>' +
            '<div class="details">' + sha + '</div>' +
            '<div class="details">' + diskLine + '</div>' +
            progressHtml +
          '</div>' +
          '<div class="actions">' + button + '</div>' +
        '</div>'
      );
    }).join('');
    if (changed('model-downloads', html)) $('model-downloads').innerHTML = html;
  }

  /* ---------- Echo switch ---------- */

  function renderEcho() {
    if (!S.echo) return;
    const checkbox = $('echo-enabled');
    if (document.activeElement !== checkbox || !echoSaving) checkbox.checked = !!S.echo.enabled;
    const pill = $('echo-pill');
    pill.textContent = S.echo.enabled ? 'On' : 'Off';
    pill.className = 'pill' + (S.echo.enabled ? ' accent' : '');
    const main = modelById(S.brains.main);
    const bigger = modelById(S.brains.bigger);
    const ready = !!(main && main.detected);
    $('echo-note').textContent = S.echo.enabled
      ? (ready
          ? 'Echo is on. The desktop agent uses the main brain below with the llama.cpp engine on the saved port.'
          : 'Echo is on, but the main brain file is missing now. Download it again or turn Echo off.')
      : 'Echo is off. The desktop agent will not use the Jarvis brain until you turn this switch on.';
    const mainText = main ? (main.name + (ready ? '' : ' (model file not in the list yet)')) : 'none picked';
    const biggerText = bigger ? (bigger.name + (bigger.detected ? '' : ' (model file not in the list yet)')) : 'none';
    $('echo-uses').textContent = 'Main brain: ' + mainText + ' · bigger brain: ' + biggerText + ' · engine: llama.cpp at ' + S.echo.engine_url + '.';
  }

  async function onEchoToggle() {
    const checkbox = $('echo-enabled');
    const wanted = checkbox.checked;
    checkbox.disabled = true;
    echoSaving = true;
    try {
      const result = await api('/api/echo/settings', { method: 'POST', body: { enabled: wanted } });
      note(result.message || (wanted ? 'Echo is on.' : 'Echo is off.'));
    } catch (error) {
      checkbox.checked = !wanted;
      note(error.message, 'error');
    } finally {
      echoSaving = false;
      checkbox.disabled = false;
    }
    await refresh(true);
  }

  /* ---------- first-run setup ---------- */

  function setupDialogOpen() {
    const dlg = $('setup-dialog');
    if (!dlg.open) dlg.showModal();
    setup.open = true;
  }

  function closeSetupDialog() {
    const dlg = $('setup-dialog');
    if (dlg.open) dlg.close();
    setup.open = false;
  }

  function setupOnState() {
    if (!S || !S.setup) return;
    if (setup.open && !setup.started && !setup.finished && !S.setup.needed) {
      // Another window started, skipped or finished setup first.
      setup.finished = true;
      closeSetupDialog();
      note('Setup was already started or finished in another window.');
      return;
    }
    if (!setup.open && S.setup.needed && !setup.finished) openSetupPicker();
  }

  function recommendedModels() {
    return (S.models || []).filter((model) => String(model.tag || '').indexOf('Recommended') === 0);
  }

  function openSetupPicker() {
    setup.step = 'picker';
    setup.started = false;
    setup.finished = false;
    setup.failed = false;
    setup.model = null;
    setup.running = false;
    setup.runId += 1;
    const recommended = recommendedModels();
    setup.selected = recommended.some((model) => model.id === S.brains.main)
      ? S.brains.main
      : (recommended[0] ? recommended[0].id : 'lfm3-1.7b');
    $('setup-title').textContent = 'Welcome to Jarvis';
    $('setup-subtitle').textContent = 'First run: pick a brain. Jarvis saves your choices in its own settings file.';
    $('setup-picker').hidden = false;
    $('setup-progress').hidden = true;
    $('setup-done').hidden = true;
    $('setup-error').hidden = true;
    $('setup-job-error').hidden = true;
    $('setup-start-error').hidden = true;
    $('setup-running-note').hidden = true;
    $('setup-skip').hidden = false;
    $('setup-cancel').hidden = true;
    $('setup-close').hidden = true;
    const next = $('setup-next');
    next.hidden = false;
    next.disabled = false;
    next.textContent = 'Continue';
    renderSetupModels();
    setupDialogOpen();
  }

  function renderSetupModels() {
    const recommended = recommendedModels();
    const html = recommended.map((model) => {
      const checked = model.id === setup.selected ? ' checked' : '';
      const selected = model.id === setup.selected ? ' selected' : '';
      const tagClass = model.slot === 'bigger' ? 'lilac' : 'accent';
      return (
        '<label class="setup-model-card' + selected + '" data-setup-model="' + esc(model.id) + '">' +
          '<input type="radio" name="setup-brain" value="' + esc(model.id) + '"' + checked + '>' +
          '<div class="grow">' +
            '<div class="model-title"><h3>' + esc(model.name) + '</h3>' + (model.tag ? '<span class="pill ' + tagClass + '">' + esc(model.tag) + '</span>' : '') + '</div>' +
            '<p class="model-summary">' + esc(model.summary) + '</p>' +
            '<div class="chips">' +
              '<span class="chip">Size ' + esc(model.size_text) + '</span>' +
              '<span class="chip">RAM ~' + gb(model.ram_gb) + ' GB</span>' +
              '<span class="chip">VRAM ~' + gb(model.vram_gb) + ' GB</span>' +
              '<span class="chip">' + esc(model.maker) + '</span>' +
            '</div>' +
            (model.detected ? '<p class="detected found">Already in the list: ' + esc(model.detected.name) + '</p>' : '') +
          '</div>' +
        '</label>'
      );
    }).join('');
    $('setup-models').innerHTML = html;
  }

  function setupShowStep(step) {
    setup.step = step;
    $('setup-picker').hidden = step !== 'picker';
    $('setup-progress').hidden = step !== 'progress';
    $('setup-done').hidden = step !== 'done';
    $('setup-skip').hidden = step !== 'picker';
    $('setup-cancel').hidden = step !== 'progress';
    $('setup-close').hidden = step !== 'done';
    $('setup-next').hidden = step === 'progress' && !setup.failed;
  }

  function setSetupRow(which, state, label, note, percent) {
    $('setup-' + which + '-pill').textContent = label;
    $('setup-' + which + '-pill').className = 'pill' + (state === 'done' ? ' ok' : (state === 'error' ? ' danger' : (state === 'busy' ? ' accent' : '')));
    $('setup-' + which + '-note').textContent = note || '';
    $('setup-' + which + '-bar').style.width = Math.max(0, Math.min(100, Number(percent) || 0)).toFixed(1) + '%';
  }

  async function setupNext() {
    if (setup.step === 'picker') {
      const chosen = document.querySelector('input[name="setup-brain"]:checked');
      const modelId = chosen ? chosen.value : setup.selected;
      if (!modelId) { $('setup-error').textContent = 'Pick a brain first.'; $('setup-error').hidden = false; return; }
      const next = $('setup-next');
      next.disabled = true;
      next.textContent = 'Starting…';
      $('setup-error').hidden = true;
      try {
        const data = await api('/api/setup/start', { method: 'POST', body: { model: modelId } });
        setup.started = true;
        setup.model = data.model;
        setup.engineInstalled = !!data.engine_installed;
        setup.modelReady = !!data.model_ready;
        setup.runId += 1;
        $('setup-title').textContent = 'Setting up ' + data.model.name;
        $('setup-subtitle').textContent = 'Jarvis saves the brain choice now, then gets the engine and model ready.';
        $('setup-progress-note').textContent = 'This downloads only what is missing. You can cancel at any time; your brain choice stays saved.';
        $('setup-job-error').hidden = true;
        setSetupRow('engine', 'waiting', 'Waiting', 'Checking the engine…', 0);
        setSetupRow('model', 'waiting', 'Waiting', 'Checking the model…', 0);
        setup.failed = false;
        setupShowStep('progress');
        await refresh(true);
        await beginSetupDownloads(setup.runId);
      } catch (error) {
        if (String(error.message || '').indexOf('already started') >= 0) {
          setup.finished = true;
          closeSetupDialog();
          note(error.message, 'error');
          await refresh(true);
        } else {
          $('setup-error').textContent = error.message;
          $('setup-error').hidden = false;
          next.disabled = false;
          next.textContent = 'Continue';
        }
      }
    } else if (setup.step === 'progress' && setup.failed) {
      setup.failed = false;
      setup.runId += 1;
      $('setup-job-error').hidden = true;
      setupShowStep('progress');
      await beginSetupDownloads(setup.runId);
    } else if (setup.step === 'done' && !setup.running) {
      await startJarvisFromSetup();
    }
  }

  function setupCancelled(runId) {
    return runId !== setup.runId || setup.finished || !setup.open;
  }

  async function waitSetupJob(runId, which, match, label) {
    const deadline = Date.now() + 2 * 60 * 60 * 1000;
    while (Date.now() < deadline) {
      if (setupCancelled(runId)) throw new Error('cancelled');
      let data;
      try { data = await api('/api/downloads'); } catch (_) { await new Promise((r) => setTimeout(r, 600)); continue; }
      const job = ((data && data.jobs) || []).find(match);
      if (job) {
        if (job.phase === 'done') {
          setSetupRow(which, 'done', 'Done', job.message || (label + ' ready.'), 100);
          return job;
        }
        if (job.phase === 'error' || job.phase === 'cancelled') {
          setSetupRow(which, 'error', 'Failed', job.message || (label + ' failed.'), Number(job.percent) || 0);
          throw new Error(job.message || (label + ' failed.'));
        }
        const phaseText = job.phase === 'downloading'
          ? 'Downloading ' + job.asset_name + ' — ' + Math.round(Number(job.percent) || 0) + '% (' + humanBytes(job.bytes) + ' of ' + humanBytes(job.total) + ')'
          : (job.phase === 'cancelling' ? 'Cancelling…' : (job.message || 'Working…'));
        setSetupRow(which, 'busy', job.phase === 'downloading' ? Math.round(Number(job.percent) || 0) + '%' : 'Working', phaseText, job.percent);
      }
      await new Promise((r) => setTimeout(r, 500));
    }
    throw new Error(label + ' timed out.');
  }

  async function ensureSetupEngine(runId) {
    if (setupCancelled(runId)) throw new Error('cancelled');
    let engine = findEngine('llama.cpp');
    if (engine && engine.installed) {
      setSetupRow('engine', 'done', 'Already installed', engine.installed.path + (engine.installed.version ? ' (' + engine.installed.version + ')' : ''), 100);
      return;
    }
    setSetupRow('engine', 'busy', 'Checking', 'Looking up the latest llama.cpp release…', 0);
    const info = await api('/api/engines/llama.cpp/release');
    const release = info.release;
    const variant = release.variants.find((item) => item.recommended) || release.variants[0];
    if (!variant) throw new Error('No llama.cpp download is available for this PC.');
    setSetupRow('engine', 'busy', 'Starting', 'Downloading ' + variant.asset_name + ' (' + humanBytes(variant.size) + ')…', 0);
    try {
      await api('/api/engines/llama.cpp/download', { method: 'POST', body: { asset_name: variant.asset_name } });
    } catch (error) {
      if (String(error.message || '').indexOf('already downloading') < 0) throw error;
    }
    await waitSetupJob(runId, 'engine', (job) => job.kind === 'engine' && job.engine_id === 'llama.cpp', 'Engine download');
    await refresh(true);
    if (setupCancelled(runId)) throw new Error('cancelled');
    engine = findEngine('llama.cpp');
    if (!engine || !engine.installed) throw new Error('The engine download finished but llama.cpp was not found. Open Engines for details.');
    setSetupRow('engine', 'done', 'Installed', engine.installed.path + (engine.installed.version ? ' (' + engine.installed.version + ')' : ''), 100);
  }

  async function ensureSetupModel(runId) {
    if (setupCancelled(runId)) throw new Error('cancelled');
    const modelId = setup.model ? setup.model.id : setup.selected;
    let model = modelById(modelId);
    if (model && model.detected) {
      setSetupRow('model', 'done', 'Already in the list', model.name + ' — ' + model.detected.name + ' (' + model.detected.size_text + ')', 100);
      return;
    }
    setSetupRow('model', 'busy', 'Starting', 'Starting download of ' + (model ? model.name : modelId) + '…', 0);
    try {
      await api('/api/models/' + encodeURIComponent(modelId) + '/download', { method: 'POST' });
    } catch (error) {
      const text = String(error.message || '');
      if (text.indexOf('already downloading') < 0 && text.indexOf('already in your models list') < 0) throw error;
      if (text.indexOf('already in your models list') >= 0) {
        await refresh(true);
        setSetupRow('model', 'done', 'Already in the list', text, 100);
        return;
      }
    }
    await waitSetupJob(runId, 'model', (job) => job.kind === 'model' && job.engine_id === modelId, 'Model download');
    await refresh(true);
    if (setupCancelled(runId)) throw new Error('cancelled');
    model = modelById(modelId);
    if (!model || !model.detected) throw new Error('The model download finished but the file was not found. Open Model checker for details.');
    setSetupRow('model', 'done', 'Downloaded', model.name + ' — ' + model.detected.name + ' (' + model.detected.size_text + ')', 100);
  }

  async function beginSetupDownloads(runId) {
    try {
      await ensureSetupEngine(runId);
      await ensureSetupModel(runId);
      if (setupCancelled(runId)) return;
      enterSetupDone();
    } catch (error) {
      if (setupCancelled(runId) || String(error.message || '') === 'cancelled') return;
      setup.failed = true;
      $('setup-job-error').textContent = error.message;
      $('setup-job-error').hidden = false;
      const next = $('setup-next');
      next.hidden = false;
      next.disabled = false;
      next.textContent = 'Try again';
      $('setup-cancel').hidden = false;
    }
  }

  function enterSetupDone() {
    setup.failed = false;
    setupShowStep('done');
    $('setup-title').textContent = 'Jarvis is ready';
    $('setup-subtitle').textContent = 'Setup finished. Everything you picked is saved in Jarvis\'s settings file.';
    $('setup-start-error').hidden = true;
    $('setup-running-note').hidden = true;
    const next = $('setup-next');
    next.hidden = false;
    next.disabled = false;
    next.textContent = 'Start Jarvis';
    $('setup-close').hidden = false;
    const main = modelById(S.brains.main);
    const engine = findEngine('llama.cpp');
    $('setup-done-summary').textContent = 'Your main brain is ' + (main ? main.name : (setup.model ? setup.model.name : 'ready')) + '. Press Start Jarvis to start the llama.cpp engine with it.';
    const facts = [
      ['Main brain', main ? main.name : (setup.model ? setup.model.name : '')],
      ['Model file', main && main.detected ? main.detected.path : 'in the models folder'],
      ['Engine', engine && engine.installed ? engine.installed.path : 'llama.cpp installed'],
      ['Endpoint', S.echo && S.echo.engine_url ? S.echo.engine_url : ''],
      ['Settings file', S.paths.settings_file]
    ];
    $('setup-done-facts').innerHTML = facts.map((fact) => '<div><dt>' + esc(fact[0]) + '</dt><dd>' + esc(fact[1]) + '</dd></div>').join('');
  }

  async function startJarvisFromSetup() {
    setup.running = true;
    const next = $('setup-next');
    next.disabled = true;
    next.textContent = 'Starting…';
    $('setup-start-error').hidden = true;
    $('setup-running-note').hidden = true;
    try {
      const result = await api('/api/engine/start', { method: 'POST' });
      const engine = result.engine || {};
      next.textContent = 'Jarvis is running';
      next.disabled = true;
      const running = $('setup-running-note');
      running.hidden = false;
      running.textContent = 'Jarvis is running at ' + (engine.endpoint || (S.echo ? S.echo.engine_url : 'http://127.0.0.1:9931')) + '. You can close this window and start using Jarvis.';
      note('Jarvis started with ' + (setup.model ? setup.model.name : 'your main brain') + '.');
      await refresh(true);
    } catch (error) {
      next.disabled = false;
      next.textContent = 'Start Jarvis';
      $('setup-start-error').textContent = error.message;
      $('setup-start-error').hidden = false;
    } finally {
      setup.running = false;
    }
  }

  async function skipSetup() {
    try {
      await api('/api/setup/complete', { method: 'POST' });
      note('Setup skipped. Jarvis keeps the default brain and settings; change them any time.');
    } catch (error) {
      note(error.message, 'error');
    }
    setup.finished = true;
    setup.runId += 1;
    closeSetupDialog();
    await refresh(true);
  }

  async function cancelSetup() {
    setup.runId += 1;
    try {
      const result = await api('/api/setup/cancel', { method: 'POST' });
      note(result.message || 'Setup cancelled.');
    } catch (error) {
      note(error.message, 'error');
    }
    setup.finished = true;
    closeSetupDialog();
    await refresh(true);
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
    if (job.phase === 'error' || job.phase === 'cancelled') {
      errorBox.hidden = false;
      errorBox.textContent = job.message || (job.broken_file_removed
        ? 'The broken file was removed. Press Retry to download it again.'
        : 'Press Retry to try again.');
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
      $('dlg-cancel').textContent = job.phase === 'cancelling' ? 'Cancelling…' : (job.active ? 'Cancel download' : 'Cancel');
      if (job.phase === 'done') {
        stopJobPolling();
        setDialogButton('Done', 'done', true);
        note(job.message);
        await refresh(true);
      } else if (job.phase === 'error' || job.phase === 'cancelled') {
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
      $('dlg-cancel').textContent = 'Cancel download';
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
    } else if (action === 'engine-start' || action === 'engine-stop') {
      event.stopPropagation();
      const id = target.dataset.engine;
      const engine = findEngine(id);
      try {
        await api('/api/engines/' + encodeURIComponent(id) + '/' + (action === 'engine-start' ? 'start' : 'stop'), { method: 'POST' });
        note((engine ? engine.name : id) + (action === 'engine-start' ? ' start requested. The log shows what happens.' : ' stopped.'));
      } catch (error) { note(error.message, 'error'); }
      await refresh(true);
    } else if (action === 'model-download') {
      const id = target.dataset.model;
      const model = modelById(id);
      target.disabled = true;
      try {
        await api('/api/models/' + encodeURIComponent(id) + '/download', { method: 'POST' });
        note('Downloading ' + (model ? model.name : id) + '. Progress is shown in the Model checker.');
      } catch (error) { note(error.message, 'error'); }
      await refresh(true);
    } else if (action === 'model-download-cancel') {
      target.disabled = true;
      try {
        await api('/api/downloads/cancel', { method: 'POST', body: { kind: 'model', id: target.dataset.model } });
        note('Cancelling download…');
      } catch (error) { note(error.message, 'error'); }
      await refresh(true);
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

  $('monitor-unload-btn').addEventListener('click', async () => {
    const running = (M && M.running_engines) || [];
    if (!running.length) return;
    const names = running.map((engine) => engine.name).join(', ');
    if (!window.confirm('Unload the model and stop ' + names + '?\n\nThis frees VRAM and RAM before you play games. You can start the engine again in Engines.')) return;
    try {
      const result = await api('/api/monitor/unload', { method: 'POST' });
      note(result.message || 'Model unloaded.');
    } catch (error) { note(error.message, 'error'); }
    await refresh(true);
  });
  $('monitor-marks-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const body = {
      vram_warn_percent: parseInt($('mon-vram-mark').value, 10),
      context_warn_percent: parseInt($('mon-context-mark').value, 10)
    };
    try {
      const result = await api('/api/monitor/settings', { method: 'POST', body: body });
      note(result.message || 'Warning marks saved.');
      await refresh(true);
    } catch (error) { note(error.message, 'error'); }
  });
  $('strata-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const port = parseInt($('strata-port').value, 10);
    const profile = $('strata-profile').value.trim();
    try {
      const result = await api('/api/engines/strata/settings', {
        method: 'POST',
        body: { port: port, profile: profile === '' ? null : profile }
      });
      note(result.message || 'Strata settings saved.');
      otherSettingsPopulated = false;
      await refresh(true);
    } catch (error) { note(error.message, 'error'); }
  });
  $('magnitude-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const port = parseInt($('magnitude-port').value, 10);
    try {
      const result = await api('/api/engines/magnitude/settings', { method: 'POST', body: { port: port } });
      note(result.message || 'Magnitude settings saved.');
      otherSettingsPopulated = false;
      await refresh(true);
    } catch (error) { note(error.message, 'error'); }
  });
  $('engine-list').addEventListener('toggle', (event) => {
    const details = event.target && event.target.closest ? event.target.closest('details[data-log-engine]') : null;
    if (details) openLogs[details.dataset.logEngine] = details.open;
  }, true);

  $('dlg-go').addEventListener('click', onDialogButton);
  $('dlg-close').addEventListener('click', () => $('engine-dialog').close());
  $('dlg-cancel').addEventListener('click', async () => {
    const id = dialog.engineId;
    const job = id ? currentJob(id) : null;
    if (id && job && job.active && job.phase !== 'cancelling') {
      try {
        await api('/api/downloads/cancel', { method: 'POST', body: { kind: 'engine', id: id } });
        note('Cancelling download…');
      } catch (error) { note(error.message, 'error'); }
    }
    $('engine-dialog').close();
  });
  $('engine-dialog').addEventListener('close', () => { stopJobPolling(); });
  $('dlg-variant').addEventListener('change', (event) => {
    dialog.selectedAsset = event.target.value;
    renderDialogRelease();
    const job = dialog.engineId ? currentJob(dialog.engineId) : null;
    if (!job || job.phase !== 'error') setDialogButton('Download', 'download', diskAllowsSelected());
    else setDialogButton('Retry', 'download', diskAllowsSelected());
  });

  /* ---------- Echo and setup controls ---------- */

  $('echo-enabled').addEventListener('change', onEchoToggle);
  $('startup-enabled').addEventListener('change', onStartupToggle);
  $('about-update-btn').addEventListener('click', checkForUpdates);
  $('setup-models').addEventListener('change', (event) => {
    const radio = event.target.closest ? event.target.closest('input[name="setup-brain"]') : null;
    if (!radio) return;
    setup.selected = radio.value;
    document.querySelectorAll('.setup-model-card').forEach((card) => {
      card.classList.toggle('selected', card.dataset.setupModel === setup.selected);
    });
  });
  $('setup-next').addEventListener('click', setupNext);
  $('setup-skip').addEventListener('click', skipSetup);
  $('setup-cancel').addEventListener('click', cancelSetup);
  $('setup-close').addEventListener('click', () => {
    setup.finished = true;
    closeSetupDialog();
  });
  $('setup-dialog').addEventListener('cancel', (event) => {
    // Escape must not leave setup halfway without stopping its downloads.
    event.preventDefault();
    if (setup.step === 'progress') cancelSetup();
    else if (setup.step === 'picker') skipSetup();
    else if (setup.step === 'done') {
      setup.finished = true;
      closeSetupDialog();
    }
  });

  /* ---------- start ---------- */

  const themeSelect = $('theme-select');
  const savedTheme = document.documentElement.dataset.theme || 'light';
  themeSelect.value = savedTheme;

  window.jarvisShowBanner = function (message, isError) {
    note(message, isError ? 'error' : undefined);
  };
  window.__jarvisReady = true;
  refresh(true);
  setInterval(() => refresh(false), 1500);
})();
