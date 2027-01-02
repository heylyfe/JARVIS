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
  let quietPopulated = false;
  let quietSaving = false;
  let petPopulated = false;
  let petSaving = false;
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
    step: 'engine', // engine | model | quant | progress | done
    selectedEngine: 'llama.cpp',
    selected: null, // model id
    selectedQuant: null,
    engineSizes: {}, // engine id -> { state, size, label, asset, tag, error }
    engineJob: null, // engine id being downloaded
    jobQuant: null, // quant being downloaded
    started: false,
    finished: false,
    failed: false,
    engine: null,
    model: null,
    quant: null,
    runId: 0,
    running: false
  };
  const SETUP_ENGINES = ['llama.cpp', 'strata', 'magnitude'];
  let echoSaving = false;
  let echoJobBusy = false;
  let echoJobs = [];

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
      try {
        const jobs = await api('/api/echo/jobs');
        echoJobs = Array.isArray(jobs.jobs) ? jobs.jobs : [];
      } catch (_) {
        /* the next poll retries */
      }
      render();
      try {
        M = await api('/api/monitor');
        const monitorError = $('monitor-error');
        if (monitorError) monitorError.hidden = true;
        renderMonitor();
      } catch (error) {
        const monitorError = $('monitor-error');
        if (monitorError) {
          monitorError.textContent = 'Monitor did not answer: ' + (error.message || 'unknown error');
          monitorError.hidden = false;
        }
        if (showErrors) note(error.message, 'error');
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
    renderEchoJobs();
    setupOnState();
    renderBrain();
    renderSpeech();
    renderEngines();
    populateOtherSettings();
    renderFolder();
    renderStorage();
    renderEngine();
    renderPet();
    renderStartup();
    renderQuietHours();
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

  /* ---------- Quiet hours ---------- */

  function renderQuietHours() {
    if (!S || !S.quiet_hours) return;
    const quiet = S.quiet_hours;
    const enabled = $('quiet-enabled');
    const start = $('quiet-start');
    const end = $('quiet-end');
    if (!enabled || !start || !end) return;
    if (!quietPopulated) {
      quietPopulated = true;
      enabled.checked = !!quiet.enabled;
      start.value = quiet.start || '22:00';
      end.value = quiet.end || '07:00';
    }
    if (!quietSaving && document.activeElement !== enabled) enabled.checked = !!quiet.enabled;
    if (!quietSaving && document.activeElement !== start) start.value = quiet.start || '22:00';
    if (!quietSaving && document.activeElement !== end) end.value = quiet.end || '07:00';
    const pill = $('quiet-pill');
    if (pill) {
      pill.textContent = quiet.enabled ? 'On' : 'Off';
      pill.className = 'pill' + (quiet.enabled ? ' accent' : '');
    }
    setText('quiet-note', quiet.enabled
      ? 'On: quiet from ' + quiet.start + ' to ' + quiet.end + '. Jarvis does not speak and the pill dims during this window.'
      : 'Off: Jarvis speaks at all times and the pill stays bright.');
  }

  async function saveQuietHours() {
    if (quietSaving) return;
    const wanted = {
      enabled: !!$('quiet-enabled').checked,
      start: $('quiet-start').value,
      end: $('quiet-end').value
    };
    quietSaving = true;
    $('quiet-save').disabled = true;
    try {
      const result = await api('/api/quiet-hours', { method: 'POST', body: wanted });
      $('quiet-message').textContent = result.message || 'Quiet hours saved.';
      note(result.message || 'Quiet hours saved.');
    } catch (error) {
      $('quiet-message').textContent = error.message;
      note(error.message, 'error');
    } finally {
      quietSaving = false;
      $('quiet-save').disabled = false;
    }
    await refresh(true);
  }

  /* ---------- About and updates ---------- */

  function renderAbout() {
    const about = S && S.about;
    if (!about) return;
    setText('about-version', about.version || '');
    setText('about-release', about.release || '');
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
        '<div class="hint">' + esc(slot.model ? (slot.model.maker + ' · ' + slot.model.params + ' · ' + (slot.id === 'main' ? (S.brains.main_quant || slot.model.selected_quant || slot.model.quant) : slot.model.default_quant || slot.model.quant)) : '') + '</div>' +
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
        'Quant ' + (model.selected === 'main' ? (S.brains.main_quant || model.selected_quant || model.quant) : (model.default_quant || model.quant)),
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

  /* ---------- listening / speech models ---------- */

  function speechJobText(job) {
    if (!job) return '';
    if (job.phase === 'downloading') return 'Downloading ' + job.asset_name + ' — ' + Math.round(Number(job.percent) || 0) + '% (' + humanBytes(job.bytes) + ' of ' + humanBytes(job.total) + ')';
    if (job.phase === 'verifying') return 'Checking size and SHA-256…';
    if (job.phase === 'extracting') return job.message || 'Saving the model file…';
    if (job.phase === 'cancelling') return 'Cancelling…';
    if (job.phase === 'error') return job.message || 'Download failed.';
    return job.message || '';
  }

  function renderSpeech() {
    const speech = S.speech || { models: [] };
    const now = speech.fallback
      ? (speech.message || 'JARVIS listens with TinyASR.')
      : 'JARVIS listens with ' + (speech.uses_name || 'TinyASR') + '.';
    setText('speech-now', now);
    const html = (speech.models || []).map((model) => {
      const job = model.download_job;
      const active = job && (job.phase === 'downloading' || job.phase === 'verifying' || job.phase === 'extracting' || job.phase === 'cancelling');
      const failed = job && job.phase === 'error';
      const languageText = model.supports_french
        ? 'English and French'
        : (model.supports_language ? 'English only' : 'Language not selectable; English only');
      const chips = [
        'Size ' + model.size_text,
        'Memory ~' + model.memory_text,
        'Licence: ' + model.license,
        languageText
      ].map((chip) => '<span class="chip">' + esc(chip) + '</span>').join('');
      const pills = [];
      if (model.selected) pills.push('<span class="pill accent">Chosen</span>');
      if (speech.uses === model.id) pills.push('<span class="pill ok">In use now</span>');
      if (model.downloaded && !model.included) pills.push('<span class="pill ok">Downloaded</span>');
      if (model.included) pills.push('<span class="pill">Included</span>');
      if (model.problem) pills.push('<span class="pill danger">Incomplete</span>');
      let buttons = '';
      if (model.selected) {
        buttons += '<button type="button" class="btn primary" disabled>Chosen ✓</button>';
      } else {
        buttons += '<button type="button" class="btn secondary" data-action="speech-use" data-model="' + esc(model.id) + '">Use</button>';
      }
      if (!model.included) {
        if (active) {
          buttons += ' <button type="button" class="btn ghost" data-action="speech-cancel" data-model="' + esc(model.id) + '">Cancel</button>';
        } else {
          const label = failed ? 'Retry download' : (model.downloaded ? 'Download again' : 'Download');
          const cls = failed ? 'btn primary' : 'btn secondary';
          buttons += ' <button type="button" class="' + cls + '" data-action="speech-download" data-model="' + esc(model.id) + '">' + label + '</button>';
        }
        if (model.removable) {
          buttons += ' <button type="button" class="btn danger" data-action="speech-remove" data-model="' + esc(model.id) + '">Remove</button>';
        }
      }
      const jobText = job ? speechJobText(job) : '';
      return (
        '<article class="card model-card' + (model.selected ? ' selected' : '') + '">' +
          '<div>' +
            '<div class="model-title"><h3>' + esc(model.name) + '</h3>' + pills.join('') + '</div>' +
            '<p class="model-summary">' + esc(model.summary) + '</p>' +
            '<div class="chips">' + chips + '</div>' +
            '<p class="hint">' + esc(model.note) + '</p>' +
            (model.problem ? '<p class="alert">' + esc(model.problem) + '</p>' : '') +
            (jobText ? '<p class="hint">' + esc(jobText) + '</p>' : '') +
            (model.downloaded && !model.included && job && job.phase === 'done' ? '<p class="hint">' + esc(job.message || '') + '</p>' : '') +
          '</div>' +
          '<div class="model-actions">' + buttons + '</div>' +
        '</article>'
      );
    }).join('');
    if (changed('speech-list', html)) $('speech-list').innerHTML = html;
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
              (engine.needs ? '<p class="hint engine-note">Needs: ' + esc(engine.needs) + '</p>' : '') +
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
    const watchdog = (S.settings && S.settings.watchdog) || S.watchdog || { enabled: true };
    const watchdogBox = $('watchdog-enabled');
    if (watchdogBox && document.activeElement !== watchdogBox) watchdogBox.checked = !!watchdog.enabled;
    const watchdogPill = $('watchdog-pill');
    if (watchdogPill) {
      watchdogPill.textContent = watchdog.enabled ? 'On' : 'Off';
      watchdogPill.className = 'pill' + (watchdog.enabled ? ' accent' : '');
    }
    setText('watchdog-note', watchdog.enabled
      ? 'On: a managed engine that exits on its own is restarted once, then Jarvis stops retrying if it crashes again.'
      : 'Off: a managed engine that exits on its own stays stopped until you start it again.');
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

    const opts = (S.settings && S.settings.engine) || {};
    const kv = opts.kv_cache_type || 'f16';
    const layers = (opts.gpu_layers === null || opts.gpu_layers === undefined)
      ? 'Auto (--n-gpu-layers 99)'
      : (Number(opts.gpu_layers) === 0 ? '0 / CPU (--n-gpu-layers 0)' : opts.gpu_layers + ' (--n-gpu-layers ' + opts.gpu_layers + ')');
    const facts = [
      ['Engine', engine.binary || 'Not started yet. Start needs llama.cpp installed.'],
      ['Model', engine.model || ('Uses the main brain model file and ' + (S.brains.main_quant || 'default') + ' quant when started.')],
      ['Endpoint', engine.endpoint || ('http://127.0.0.1:' + (S.settings.engine.port || 9931) + '/v1 (when running)')],
      ['Context size', (opts.context_tokens || S.settings.engine.context_tokens || 8192) + ' tokens (--ctx-size)'],
      ['KV cache type', kv + ' (--cache-type-k ' + kv + ' --cache-type-v ' + kv + ')'],
      ['GPU layers', layers],
      ['GPU device', engine.gpu_device ? engine.gpu_device : (Number(opts.gpu_layers) === 0 ? 'None (CPU)' : 'Automatic')],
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
      $('eng-kv-cache').value = S.settings.engine.kv_cache_type || 'f16';
      $('eng-gpu-layers').value = (S.settings.engine.gpu_layers === null || S.settings.engine.gpu_layers === undefined) ? '' : S.settings.engine.gpu_layers;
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
    const sp = M.speed || {};
    const speedPill = $('mon-speed-engine');
    speedPill.textContent = sp.engine_name || (running.length ? 'No speed reported' : 'No engine');
    speedPill.className = 'pill' + (sp.reported ? ' accent' : '');
    if (sp.tokens_per_second !== null && sp.tokens_per_second !== undefined) {
      setBig('mon-speed-tps', (Math.round(Number(sp.tokens_per_second) * 10) / 10).toFixed(1) + ' tok/s', false);
    } else {
      setBig('mon-speed-tps', 'Not reported', true);
    }
    setText('mon-speed-tps-note', sp.tokens_per_second_note || '');
    if (sp.model_load_ms !== null && sp.model_load_ms !== undefined) {
      const ms = Number(sp.model_load_ms);
      setBig('mon-speed-load', ms >= 1000 ? (ms / 1000).toFixed(2) + ' s' : Math.round(ms) + ' ms', false);
    } else {
      setBig('mon-speed-load', 'Not reported', true);
    }
    setText('mon-speed-load-note', sp.model_load_note || '');
    if (sp.reply_latency_ms !== null && sp.reply_latency_ms !== undefined) {
      const ms = Number(sp.reply_latency_ms);
      setBig('mon-speed-latency', ms >= 1000 ? (ms / 1000).toFixed(2) + ' s' : Math.round(ms) + ' ms', false);
    } else {
      setBig('mon-speed-latency', 'Not reported', true);
    }
    setText('mon-speed-latency-note', sp.reply_latency_note || '');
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
      '. Speed: tokens per second from llama-server /metrics, model load time from its log, reply latency only when the engine reports it. VRAM total: the shared Windows GPU sensor package used by resource-engine; VRAM used: Windows GPU Process Memory counters for the running Jarvis engine. RAM: Windows physical memory or Linux /proc/meminfo. Power: nvidia-smi or a Linux hwmon sensor when present. No value is estimated.');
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
    const jobActive = (job) => !!(job && (job.phase === 'downloading' || job.phase === 'verifying' || job.phase === 'extracting' || job.phase === 'cancelling'));
    const html = (S.models || []).map((model) => {
      const quants = model.quants || [];
      if (!quants.length) {
        return (
          '<div class="model-row download-row"><div class="grow">' +
            '<div class="name">' + esc(model.name) + '</div>' +
            '<div class="details">No stable direct download for this model.</div>' +
          '</div></div>'
        );
      }
      const job = model.download_job;
      const anyActive = jobActive(job);
      return quants.map((quant) => {
        const repo = quant.repo || (model.download && model.download.repo) || '';
        const needed = Number(quant.size_bytes) + reserve;
        const enough = free >= needed;
        const found = model.detected && model.detected.name && model.detected.name.toLowerCase() === String(quant.file).toLowerCase()
          ? model.detected
          : (quant.downloaded ? { name: quant.file, size_text: quant.size_text, in_models_folder: true } : null);
        const importedOutside = !!(found && found.in_models_folder === false);
        const qJob = job && job.asset_name === quant.file ? job : null;
        const active = jobActive(qJob);
        const mainPill = model.selected === 'main' && quant.selected ? ' <span class="pill accent">Main brain</span>' : '';
        const defaultPill = quant.recommended ? ' <span class="pill lilac">Default</span>' : '';
        const foundPill = found ? ' <span class="pill ok">' + (importedOutside ? 'Imported: ' : 'Found: ') + esc(found.name) + '</span>' : '';
        const diskLine = enough
          ? '<span class="disk-ok">Disk OK</span> ' + humanBytes(free) + ' free — needs ' + esc(quant.size_text) + ' plus ' + humanBytes(reserve) + ' kept free.'
          : '<span class="disk-bad">Not enough disk space</span> ' + humanBytes(free) + ' free — needs ' + esc(quant.size_text) + ' plus ' + humanBytes(reserve) + ' kept free. Free up space first.';
        let progressHtml = '';
        if (qJob) {
          let line = '';
          if (qJob.phase === 'downloading') line = 'Downloading ' + qJob.asset_name + ' — ' + Math.round(qJob.percent) + '% (' + humanBytes(qJob.bytes) + ' of ' + humanBytes(qJob.total) + ')';
          else if (qJob.phase === 'cancelling') line = 'Cancelling download…';
          else if (qJob.phase === 'verifying') line = 'Checking size and SHA-256…';
          else if (qJob.phase === 'extracting') line = 'Saving ' + qJob.asset_name + ' to the models folder…';
          if (line) {
            progressHtml = '<div class="engine-progress">' + esc(line) + '</div>' +
              '<div class="progress"><div class="bar" style="width:' + Math.max(0, Math.min(100, Number(qJob.percent) || 0)).toFixed(1) + '%"></div></div>';
          } else if (qJob.phase === 'error') {
            progressHtml = '<div class="engine-progress failed">Download failed: ' + esc(qJob.message) + '</div>';
          } else if (qJob.phase === 'cancelled') {
            progressHtml = '<div class="engine-progress failed">' + esc(qJob.message) + '</div>';
          } else if (qJob.phase === 'done') {
            progressHtml = '<div class="engine-progress">' + esc(qJob.message) + '</div>';
          }
        }
        let button;
        if (active) {
          button = '<button type="button" class="btn primary" disabled>' + (qJob.phase === 'cancelling' ? 'Cancelling…' : 'Downloading…') + '</button>';
          if (qJob.phase !== 'cancelling') {
            button += ' <button type="button" class="btn ghost" data-action="model-download-cancel" data-model="' + esc(model.id) + '">Cancel</button>';
          }
        } else if (anyActive) {
          button = '<button type="button" class="btn secondary" disabled>Download in progress…</button>';
        } else if (importedOutside) {
          button = '<button type="button" class="btn secondary" disabled>Already in the list</button><span class="hint">Imported from <code>' + esc(found.path) + '</code>. Forget it in the Model checker first to download a copy into the models folder.</span>';
        } else if (!enough) {
          button = '<button type="button" class="btn primary" disabled>Download</button>';
        } else {
          const retry = qJob && (qJob.phase === 'error' || qJob.phase === 'cancelled');
          button = '<button type="button" class="btn ' + (retry ? 'primary' : 'secondary') + '" data-action="model-download" data-model="' + esc(model.id) + '" data-quant="' + esc(quant.quant) + '">' + (retry ? 'Retry download' : (found ? 'Download again' : 'Download')) + '</button>';
        }
        const sha = quant.sha256
          ? 'SHA-256 <code class="sha">' + esc(quant.sha256) + '</code> — checked after download.'
          : 'The source publishes no SHA-256 for this file; Jarvis checks the size only.';
        return (
          '<div class="model-row download-row" data-quant="' + esc(quant.quant) + '">' +
            '<div class="grow">' +
              '<div class="name">' + esc(model.name) + ' — ' + esc(quant.quant) + defaultPill + mainPill + foundPill + '</div>' +
              '<div class="details">' + esc(quant.size_text) + ' (' + Number(quant.size_bytes).toLocaleString() + ' bytes) · RAM ~' + gb(quant.ram_gb) + ' GB · VRAM ~' + gb(quant.vram_gb) + ' GB · ' + esc(model.license) + '</div>' +
              '<div class="details">' + esc(quant.note || '') + '</div>' +
              '<div class="details">File <code>' + esc(quant.file) + '</code> in <code>' + esc(repo) + '</code> · <a href="' + esc(quant.url) + '" target="_blank" rel="noreferrer">Hugging Face file</a></div>' +
              '<div class="details">' + sha + '</div>' +
              '<div class="details">' + diskLine + '</div>' +
              progressHtml +
            '</div>' +
            '<div class="actions">' + button + '</div>' +
          '</div>'
        );
      }).join('');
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

  function renderEchoJobs() {
    const box = $('echo-jobs');
    if (!box) return;
    const jobs = Array.isArray(echoJobs) ? echoJobs.slice().reverse() : [];
    let html;
    if (!jobs.length) {
      html = '<p class="hint">No long Echo jobs yet. Echo lists a job here after more than 30 seconds of actions.</p>';
    } else {
      html = jobs.map((job) => {
        const lines = (job.actions || []).map((line) => '<li>' + esc(line) + '</li>').join('');
        let undo;
        if (job.undone) {
          undo = '<p class="hint">Undone.</p>';
        } else if (job.undo === 'available') {
          undo = '<div class="btn-row"><button type="button" class="btn secondary" data-echo-undo="' + esc(job.id) + '">Undo last action</button></div>' +
            '<p class="hint">' + esc(job.undo_note || '') + '</p>';
        } else {
          undo = '<p class="hint">' + esc(job.undo_note || 'cannot undo this one') + '</p>';
        }
        const pill = job.undone ? 'Undone' : (job.undo === 'available' ? 'Undo ready' : 'No undo');
        return '<div class="echo-job">' +
          '<div class="row-between"><strong>' + esc(job.title) + '</strong><span class="pill">' + pill + '</span></div>' +
          '<ul class="echo-job-lines">' + lines + '</ul>' + undo +
          '</div>';
      }).join('');
    }
    if (changed('echo-jobs', html)) box.innerHTML = html;
  }

  async function undoEchoJob(id) {
    if (echoJobBusy) return;
    echoJobBusy = true;
    try {
      const result = await api('/api/echo/jobs/undo', { method: 'POST', body: { id: id } });
      note(result.message || 'Undid the last action.');
    } catch (error) {
      note(error.message, 'error');
    } finally {
      echoJobBusy = false;
    }
    await refresh(true);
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

  /* ---------- pixel pet ---------- */

  function petName(id) {
    const pet = (S && S.pets ? S.pets : []).find((item) => item.id === id);
    return pet ? pet.name : '';
  }

  function drawPetCanvas(canvas, pixels) {
    if (!canvas || !pixels || !pixels.length) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const side = 16;
    const cell = Math.max(1, Math.floor(canvas.width / side));
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    for (let y = 0; y < side; y++) {
      for (let x = 0; x < side; x++) {
        const color = pixels[y * side + x];
        if (!color) continue;
        ctx.fillStyle = color;
        ctx.fillRect(x * cell, y * cell, cell, cell);
      }
    }
  }

  function renderPet() {
    if (!S || !S.pet || !Array.isArray(S.pets)) return;
    const pet = S.pet;
    const enabled = $('pet-enabled');
    const size = $('pet-size');
    const reactions = $('pet-reactions');
    if (!petPopulated) {
      petPopulated = true;
      enabled.checked = !!pet.enabled;
      size.value = String(pet.size || 2);
      reactions.checked = pet.reactions !== false;
    }
    if (!petSaving && document.activeElement !== enabled) enabled.checked = !!pet.enabled;
    if (!petSaving && document.activeElement !== size) size.value = String(pet.size || 2);
    if (!petSaving && document.activeElement !== reactions) reactions.checked = pet.reactions !== false;
    const pill = $('pet-pill');
    pill.textContent = pet.enabled ? 'On' : 'Off';
    pill.className = 'pill' + (pet.enabled ? ' accent' : '');
    const name = pet.pet === 'none' ? 'no pet' : (petName(pet.pet) || pet.pet);
    const sizeText = ({ 1: 'small', 2: 'medium', 3: 'large' })[pet.size] || 'medium';
    const reactionsText = pet.reactions !== false ? 'Reactions on: sleeps when idle, looks up on wake, hops once when a task or download finishes.' : 'Reactions off: the pet stays still.';
    $('pet-note').textContent = (pet.enabled
      ? 'On: ' + name + ', ' + sizeText + ' size. On Windows it sits at the left of the wake pill and is also the tray icon. On Linux the settings are saved for jarvis-host, but the floating pill overlay and tray icon are Windows-only.'
      : 'Off: the wake pill shows its status dot only and the tray keeps the Jarvis logo. On Linux the floating pill overlay and tray icon are Windows-only.') + ' ' + reactionsText;
    if (changed('pet-choices', { pets: S.pets, pet: pet.pet })) {
      const html = S.pets.map((item) => {
        const checked = item.id === pet.pet ? ' checked' : '';
        const selected = item.id === pet.pet ? ' selected' : '';
        return (
          '<label class="pet-card' + selected + '" data-pet="' + esc(item.id) + '">' +
            '<input type="radio" name="pet-choice" value="' + esc(item.id) + '"' + checked + '>' +
            '<canvas class="pet-preview" width="64" height="64" data-pet-preview="' + esc(item.id) + '" aria-hidden="true"></canvas>' +
            '<div class="grow">' +
              '<div class="pet-name">' + esc(item.name) + '</div>' +
              '<div class="hint mono">' + esc(item.id) + '</div>' +
            '</div>' +
          '</label>'
        );
      }).join('');
      $('pet-choices').innerHTML = html;
      S.pets.forEach((item) => drawPetCanvas(document.querySelector('canvas[data-pet-preview="' + item.id + '"]'), item.idle));
    }
  }

  async function savePetSettings() {
    if (petSaving) return;
    const radio = document.querySelector('input[name="pet-choice"]:checked');
    const enabledBox = $('pet-enabled');
    const wanted = {
      enabled: !!enabledBox.checked,
      pet: radio ? radio.value : ((S && S.pet && S.pet.pet) || 'sunset'),
      size: parseInt($('pet-size').value, 10) || 2,
      reactions: !!$('pet-reactions').checked
    };
    petSaving = true;
    $('pet-save').disabled = true;
    try {
      const result = await api('/api/pet/settings', { method: 'POST', body: wanted });
      $('pet-message').textContent = result.message || 'Pet settings saved.';
      note(result.message || 'Pet settings saved.');
    } catch (error) {
      $('pet-message').textContent = error.message;
      note(error.message, 'error');
    } finally {
      petSaving = false;
      $('pet-save').disabled = false;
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

  function setupEngineList() {
    return (S.engines || []).filter((engine) => SETUP_ENGINES.indexOf(engine.id) >= 0);
  }

  function setupEngineSizeText(info) {
    if (!info || info.state === 'loading') return 'Checking the latest GitHub release for the real download size…';
    if (info.state === 'error') return 'Size not shown now: ' + info.error + '. Jarvis checks it again when the download starts.';
    return 'Download size ' + info.label + ' · ' + info.asset + (info.tag ? ' · release ' + info.tag : '');
  }

  function renderSetupEngines() {
    const html = setupEngineList().map((engine) => {
      const checked = engine.id === setup.selectedEngine ? ' checked' : '';
      const selected = engine.id === setup.selectedEngine ? ' selected' : '';
      const installed = engine.installed;
      const roleClass = engine.id === 'llama.cpp' ? 'accent' : '';
      return (
        '<label class="setup-model-card' + selected + '" data-setup-engine="' + esc(engine.id) + '">' +
          '<input type="radio" name="setup-engine" value="' + esc(engine.id) + '"' + checked + '>' +
          '<div class="grow">' +
            '<div class="model-title"><h3>' + esc(engine.name) + '</h3><span class="pill ' + roleClass + '">' + esc(engine.role) + '</span>' +
            (installed ? '<span class="pill ok">Installed</span>' : '<span class="pill">Not installed</span>') + '</div>' +
            '<p class="model-summary">' + esc(engine.summary) + '</p>' +
            '<p class="hint"><strong>Needs:</strong> ' + esc(engine.needs || engine.note || '') + '</p>' +
            '<div class="chips"><span class="chip">' + esc(setupEngineSizeText(setup.engineSizes[engine.id])) + '</span>' +
              (installed ? '<span class="chip">Installed: ' + esc(installed.path) + '</span>' : '') + '</div>' +
          '</div>' +
        '</label>'
      );
    }).join('');
    $('setup-engines').innerHTML = html;
  }

  async function loadSetupEngineSizes() {
    const runId = setup.runId;
    const list = setupEngineList();
    list.forEach((engine) => {
      if (!setup.engineSizes[engine.id]) setup.engineSizes[engine.id] = { state: 'loading' };
    });
    renderSetupEngines();
    await Promise.all(list.map(async (engine) => {
      try {
        const info = await api('/api/engines/' + encodeURIComponent(engine.id) + '/release');
        const release = (info && info.release) || {};
        const variants = release.variants || [];
        const variant = variants.find((item) => item.recommended) || variants[0];
        if (!variant) throw new Error('no download asset is available for this PC');
        setup.engineSizes[engine.id] = {
          state: 'ready',
          size: variant.size,
          label: humanBytes(variant.size),
          asset: variant.asset_name,
          tag: release.tag || ''
        };
      } catch (error) {
        setup.engineSizes[engine.id] = { state: 'error', error: error.message || 'GitHub did not answer' };
      }
      if (runId === setup.runId && setup.open) renderSetupEngines();
    }));
  }

  function defaultQuantForModel(model) {
    const quants = model.quants || [];
    if (!quants.length) return null;
    const fits = quants.find((q) => q.vram_recommended);
    if (fits) return fits.quant;
    if (model.selected === 'main' && S.brains.main_quant && quants.some((q) => q.quant === S.brains.main_quant)) {
      return S.brains.main_quant;
    }
    return model.default_quant || quants[0].quant;
  }

  function selectSetupModel(modelId) {
    setup.selected = modelId;
    const model = modelById(modelId);
    setup.selectedQuant = model ? defaultQuantForModel(model) : null;
  }

  function openSetupPicker() {
    setup.started = false;
    setup.finished = false;
    setup.failed = false;
    setup.engine = null;
    setup.model = null;
    setup.quant = null;
    setup.running = false;
    setup.engineSizes = {};
    setup.engineJob = null;
    setup.jobQuant = null;
    setup.runId += 1;
    const model = modelById(S.brains.main) || modelById('lfm3-1.7b') || (S.models || [])[0];
    setup.selected = model ? model.id : 'lfm3-1.7b';
    setup.selectedQuant = model ? defaultQuantForModel(model) : null;
    setup.selectedEngine = SETUP_ENGINES.indexOf(S.active_engine) >= 0 ? S.active_engine : 'llama.cpp';
    $('setup-title').textContent = 'Welcome to Jarvis';
    $('setup-subtitle').textContent = 'First run: pick an engine, a model and a quant. Jarvis saves your choices in its own settings file.';
    ['setup-error', 'setup-model-error', 'setup-quant-error', 'setup-job-error', 'setup-start-error', 'setup-running-note'].forEach((id) => { $(id).hidden = true; });
    setupShowStep('engine');
    renderSetupEngines();
    renderSetupModels();
    renderSetupQuants();
    setupDialogOpen();
    loadSetupEngineSizes();
  }

  function renderSetupModels() {
    const models = S.models || [];
    const html = models.map((model) => {
      const checked = model.id === setup.selected ? ' checked' : '';
      const selected = model.id === setup.selected ? ' selected' : '';
      const tagClass = model.slot === 'bigger' ? 'lilac' : 'accent';
      const quants = model.quants || [];
      const quantList = quants.map((q) => q.quant).join(', ');
      return (
        '<label class="setup-model-card' + selected + '" data-setup-model="' + esc(model.id) + '">' +
          '<input type="radio" name="setup-model" value="' + esc(model.id) + '"' + checked + '>' +
          '<div class="grow">' +
            '<div class="model-title"><h3>' + esc(model.name) + '</h3>' + (model.tag ? '<span class="pill ' + tagClass + '">' + esc(model.tag) + '</span>' : '') + '</div>' +
            '<p class="model-summary">' + esc(model.summary) + '</p>' +
            '<div class="chips">' +
              '<span class="chip">' + quants.length + ' quant' + (quants.length === 1 ? '' : 's') + '</span>' +
              '<span class="chip">Default ' + esc(model.default_quant || model.quant) + ' · ' + esc(model.size_text) + '</span>' +
              '<span class="chip">' + esc(model.maker) + '</span>' +
            '</div>' +
            (quantList ? '<p class="hint">Quants: ' + esc(quantList) + '</p>' : '') +
            (model.detected ? '<p class="detected found">Already in the list: ' + esc(model.detected.name) + '</p>' : '') +
          '</div>' +
        '</label>'
      );
    }).join('');
    $('setup-models').innerHTML = html;
  }

  function renderSetupQuants() {
    const model = modelById(setup.selected);
    const quants = model ? (model.quants || []) : [];
    $('setup-quant-model').textContent = model ? model.name : '';
    const html = quants.map((quant) => {
      const checked = quant.quant === setup.selectedQuant ? ' checked' : '';
      const selected = quant.quant === setup.selectedQuant ? ' selected' : '';
      const downloaded = !!quant.downloaded;
      return (
        '<label class="setup-model-card' + selected + '" data-setup-quant="' + esc(quant.quant) + '">' +
          '<input type="radio" name="setup-quant" value="' + esc(quant.quant) + '"' + checked + '>' +
          '<div class="grow">' +
            '<div class="model-title"><h3>' + esc(quant.quant) + '</h3>' +
              (quant.vram_recommended ? '<span class="pill ok">Recommended for this PC</span>' : '') +
              (quant.recommended ? '<span class="pill lilac">Default quant</span>' : '') +
              (downloaded ? '<span class="pill ok">In models folder</span>' : '') + '</div>' +
            '<div class="chips">' +
              '<span class="chip">Size ' + esc(quant.size_text) + ' (' + Number(quant.size_bytes).toLocaleString() + ' bytes)</span>' +
              '<span class="chip">RAM ~' + gb(quant.ram_gb) + ' GB</span>' +
              '<span class="chip">VRAM ~' + gb(quant.vram_gb) + ' GB</span>' +
            '</div>' +
            (quant.vram_reason ? '<p class="hint"><strong>' + esc(quant.vram_reason) + '</strong> · detected from this PC\'s graphics hardware.</p>' : '') +
            (quant.note ? '<p class="hint">' + esc(quant.note) + '</p>' : '') +
            '<p class="hint">File <code>' + esc(quant.file) + '</code></p>' +
          '</div>' +
        '</label>'
      );
    }).join('');
    $('setup-quants').innerHTML = html || '<p class="empty">This model has no listed GGUF quant.</p>';
  }

  function setupShowStep(step) {
    setup.step = step;
    $('setup-engine-step').hidden = step !== 'engine';
    $('setup-model-step').hidden = step !== 'model';
    $('setup-quant-step').hidden = step !== 'quant';
    $('setup-progress').hidden = step !== 'progress';
    $('setup-done').hidden = step !== 'done';
    $('setup-skip').hidden = !(step === 'engine' || step === 'model' || step === 'quant');
    $('setup-back').hidden = !(step === 'model' || step === 'quant');
    $('setup-cancel').hidden = step !== 'progress';
    $('setup-close').hidden = step !== 'done';
    const next = $('setup-next');
    next.hidden = step === 'progress' && !setup.failed;
    next.disabled = false;
    next.textContent = step === 'engine' || step === 'model' ? 'Continue' : (step === 'quant' ? 'Download and install' : (step === 'progress' ? 'Try again' : 'Start Jarvis'));
  }

  function setSetupRow(which, state, label, note, percent) {
    $('setup-' + which + '-pill').textContent = label;
    $('setup-' + which + '-pill').className = 'pill' + (state === 'done' ? ' ok' : (state === 'error' ? ' danger' : (state === 'busy' ? ' accent' : '')));
    $('setup-' + which + '-note').textContent = note || '';
    $('setup-' + which + '-bar').style.width = Math.max(0, Math.min(100, Number(percent) || 0)).toFixed(1) + '%';
  }

  async function setupNext() {
    if (setup.step === 'engine') {
      const chosen = document.querySelector('input[name="setup-engine"]:checked');
      setup.selectedEngine = chosen ? chosen.value : setup.selectedEngine;
      if (SETUP_ENGINES.indexOf(setup.selectedEngine) < 0) {
        $('setup-error').textContent = 'Pick an engine first.';
        $('setup-error').hidden = false;
        return;
      }
      $('setup-error').hidden = true;
      renderSetupModels();
      setupShowStep('model');
    } else if (setup.step === 'model') {
      const chosen = document.querySelector('input[name="setup-model"]:checked');
      const modelId = chosen ? chosen.value : setup.selected;
      if (!modelId) {
        $('setup-model-error').textContent = 'Pick a model first.';
        $('setup-model-error').hidden = false;
        return;
      }
      if (modelId !== setup.selected) {
        selectSetupModel(modelId);
      } else if (!setup.selectedQuant) {
        setup.selectedQuant = defaultQuantForModel(modelById(modelId));
      }
      $('setup-model-error').hidden = true;
      renderSetupQuants();
      setupShowStep('quant');
    } else if (setup.step === 'quant') {
      const chosen = document.querySelector('input[name="setup-quant"]:checked');
      const quantId = chosen ? chosen.value : setup.selectedQuant;
      if (!quantId) {
        $('setup-quant-error').textContent = 'Pick a quant first.';
        $('setup-quant-error').hidden = false;
        return;
      }
      setup.selectedQuant = quantId;
      const next = $('setup-next');
      next.disabled = true;
      next.textContent = 'Starting…';
      $('setup-quant-error').hidden = true;
      try {
        const data = await api('/api/setup/start', {
          method: 'POST',
          body: { engine: setup.selectedEngine, model: setup.selected, quant: quantId }
        });
        setup.started = true;
        setup.engine = data.engine || { id: setup.selectedEngine, name: setup.selectedEngine };
        setup.model = data.model || { id: setup.selected, name: setup.selected };
        setup.quant = data.quant || { quant: quantId };
        setup.engineInstalled = !!data.engine_installed;
        setup.modelReady = !!data.model_ready;
        setup.runId += 1;
        const engineName = setup.engine.name || setup.selectedEngine;
        const modelName = setup.model.name || setup.selected;
        const quantName = setup.quant.quant || quantId;
        $('setup-title').textContent = 'Setting up ' + modelName + ' (' + quantName + ')';
        $('setup-subtitle').textContent = 'Jarvis saved ' + engineName + ' + ' + modelName + ' + ' + quantName + '. It now downloads only what is still missing.';
        $('setup-progress-note').textContent = 'This downloads only what is missing. You can cancel at any time; your engine, model and quant choice stays saved.';
        $('setup-engine-title').textContent = '1. Engine (' + engineName + ')';
        $('setup-model-title').textContent = '2. Model (' + modelName + ' — ' + quantName + ')';
        $('setup-job-error').hidden = true;
        setSetupRow('engine', 'waiting', 'Waiting', 'Checking the engine…', 0);
        setSetupRow('model', 'waiting', 'Waiting', 'Checking the model file…', 0);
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
          $('setup-quant-error').textContent = error.message;
          $('setup-quant-error').hidden = false;
          next.disabled = false;
          next.textContent = 'Download and install';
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

  function setupBack() {
    if (setup.step === 'model') {
      renderSetupEngines();
      setupShowStep('engine');
    } else if (setup.step === 'quant') {
      renderSetupModels();
      setupShowStep('model');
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
    const engineId = setup.selectedEngine || 'llama.cpp';
    let engine = findEngine(engineId);
    const engineName = (setup.engine && setup.engine.name) || (engine ? engine.name : engineId);
    if (engine && engine.installed) {
      setSetupRow('engine', 'done', 'Already installed', engine.installed.path + (engine.installed.version ? ' (' + engine.installed.version + ')' : ''), 100);
      return;
    }
    setSetupRow('engine', 'busy', 'Checking', 'Looking up the latest ' + engineName + ' release…', 0);
    const info = await api('/api/engines/' + encodeURIComponent(engineId) + '/release');
    const release = info.release || {};
    const variants = release.variants || [];
    const variant = variants.find((item) => item.recommended) || variants[0];
    if (!variant) throw new Error('No ' + engineName + ' download is available for this PC.');
    setSetupRow('engine', 'busy', 'Starting', 'Downloading ' + variant.asset_name + ' (' + humanBytes(variant.size) + ')…', 0);
    try {
      await api('/api/engines/' + encodeURIComponent(engineId) + '/download', { method: 'POST', body: { asset_name: variant.asset_name } });
    } catch (error) {
      if (String(error.message || '').indexOf('already downloading') < 0) throw error;
    }
    setup.engineJob = engineId;
    await waitSetupJob(runId, 'engine', (job) => job.kind === 'engine' && job.engine_id === engineId, engineName + ' download');
    setup.engineJob = null;
    await refresh(true);
    if (setupCancelled(runId)) throw new Error('cancelled');
    engine = findEngine(engineId);
    if (!engine || !engine.installed) throw new Error('The engine download finished but ' + engineName + ' was not found. Open Engines for details.');
    setSetupRow('engine', 'done', 'Installed', engine.installed.path + (engine.installed.version ? ' (' + engine.installed.version + ')' : ''), 100);
  }

  async function ensureSetupModel(runId) {
    if (setupCancelled(runId)) throw new Error('cancelled');
    const modelId = setup.model ? setup.model.id : setup.selected;
    const quantId = setup.quant ? setup.quant.quant : setup.selectedQuant;
    let model = modelById(modelId);
    const quantOf = (item) => ((item && item.quants) || []).find((quant) => quant.quant === quantId) || null;
    let quant = quantOf(model);
    const label = (model ? model.name : modelId) + ' — ' + quantId;
    if (quant && quant.downloaded) {
      setSetupRow('model', 'done', 'Already in the models folder', label + ' (' + quant.size_text + ')', 100);
      return;
    }
    setSetupRow('model', 'busy', 'Starting', 'Starting download of ' + label + '…', 0);
    try {
      await api('/api/models/' + encodeURIComponent(modelId) + '/download', { method: 'POST', body: { quant: quantId } });
    } catch (error) {
      const text = String(error.message || '');
      if (text.indexOf('already downloading') < 0 && text.indexOf('already in your models list') < 0) throw error;
      if (text.indexOf('already in your models list') >= 0) {
        await refresh(true);
        setSetupRow('model', 'done', 'Already in the list', text, 100);
        return;
      }
    }
    setup.jobQuant = quantId;
    await waitSetupJob(runId, 'model', (job) => job.kind === 'model' && job.engine_id === modelId, 'Model download');
    setup.jobQuant = null;
    await refresh(true);
    if (setupCancelled(runId)) throw new Error('cancelled');
    model = modelById(modelId);
    quant = quantOf(model);
    if (!model || !quant || !quant.downloaded) throw new Error('The model download finished but the file was not found. Open Model checker for details.');
    setSetupRow('model', 'done', 'Downloaded', label + ' (' + quant.size_text + ')', 100);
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
    const engineId = setup.engine ? setup.engine.id : setup.selectedEngine;
    const engineName = setup.engine ? setup.engine.name : engineId;
    const engine = findEngine(engineId);
    const model = modelById(setup.model ? setup.model.id : S.brains.main) || modelById(S.brains.main);
    const quantId = setup.quant ? setup.quant.quant : setup.selectedQuant;
    const quant = ((model && model.quants) || []).find((item) => item.quant === quantId) || null;
    const modelName = model ? model.name : (setup.model ? setup.model.name : 'ready');
    let summary = 'Your setup is ' + engineName + ' + ' + modelName + ' (' + quantId + '). Press Start Jarvis to start ' + engineName + ' with it.';
    if (engineId !== 'llama.cpp') summary += ' ' + engineName + ' takes model and context details from its own config; if it does not start, open Engines for the exact message.';
    $('setup-done-summary').textContent = summary;
    const facts = [
      ['Engine', engine && engine.installed ? engineName + ' — ' + engine.installed.path : engineName],
      ['Model', modelName],
      ['Quant', quantId + (quant ? ' — ' + quant.size_text + ' · RAM ~' + gb(quant.ram_gb) + ' GB · VRAM ~' + gb(quant.vram_gb) + ' GB' : '')],
      ['Model file', quant ? quant.file : 'in the models folder'],
      ['Endpoint', engineId === 'llama.cpp' && S.echo && S.echo.engine_url ? S.echo.engine_url : 'Shown in Engines when it runs'],
      ['Settings file', S.paths.settings_file]
    ];
    $('setup-done-facts').innerHTML = facts.map((fact) => '<div><dt>' + esc(fact[0]) + '</dt><dd>' + esc(fact[1]) + '</dd></div>').join('');
    const speech = S.speech || {};
    const nano = (speech.models || []).find((model) => model.id === 'cohere-transcribe-2-nano') || null;
    const speechCard = $('setup-speech');
    if (nano && !nano.downloaded) {
      speechCard.hidden = false;
      $('setup-speech-note').textContent = 'Cohere Transcribe 2 Nano is the default speech model (' + nano.size_text + ', about ' + nano.memory_text + ' memory). It listens in English and French. Download it now, or later in Settings in Brain → Listening. Until then JARVIS listens with TinyASR.';
      $('setup-speech-btn').disabled = false;
      $('setup-speech-btn').textContent = 'Download Cohere Nano (' + nano.size_text + ')';
    } else {
      speechCard.hidden = true;
    }
  }

  async function startJarvisFromSetup() {
    setup.running = true;
    const next = $('setup-next');
    next.disabled = true;
    next.textContent = 'Starting…';
    $('setup-start-error').hidden = true;
    $('setup-running-note').hidden = true;
    const engineId = setup.engine ? setup.engine.id : setup.selectedEngine;
    const engineName = setup.engine ? setup.engine.name : engineId;
    const modelName = setup.model ? setup.model.name : 'your main brain';
    const quantName = setup.quant ? setup.quant.quant : setup.selectedQuant;
    try {
      const result = await api('/api/engines/' + encodeURIComponent(engineId) + '/start', { method: 'POST' });
      const status = result.engine || {};
      next.textContent = 'Jarvis is running';
      next.disabled = true;
      const running = $('setup-running-note');
      running.hidden = false;
      running.textContent = 'Jarvis is running at ' + (status.endpoint || (engineId === 'llama.cpp' && S.echo ? S.echo.engine_url : 'the endpoint shown in Engines')) + '. You can close this window and start using Jarvis.';
      note('Jarvis started with ' + engineName + ' and ' + modelName + ' (' + quantName + ').');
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
        const result = await api('/api/brain', { method: 'POST', body: { slot: target.dataset.slot, model: target.dataset.model } });
        if (result && result.message) note(result.message);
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
    } else if (action === 'speech-use') {
      target.disabled = true;
      try {
        const result = await api('/api/speech', { method: 'POST', body: { model: target.dataset.model } });
        note(result.message || 'Speech model saved.');
      } catch (error) { note(error.message, 'error'); target.disabled = false; }
      await refresh(true);
    } else if (action === 'speech-download') {
      target.disabled = true;
      try {
        await api('/api/speech/' + encodeURIComponent(target.dataset.model) + '/download', { method: 'POST' });
        note('Download started. Progress is shown in Listening.');
      } catch (error) { note(error.message, 'error'); target.disabled = false; }
      await refresh(true);
    } else if (action === 'speech-cancel') {
      target.disabled = true;
      try {
        await api('/api/downloads/cancel', { method: 'POST', body: { kind: 'speech', id: target.dataset.model } });
        note('Cancelling download…');
      } catch (error) { note(error.message, 'error'); }
      await refresh(true);
    } else if (action === 'speech-remove') {
      const speech = S.speech || {};
      const model = (speech.models || []).find((item) => item.id === target.dataset.model);
      if (!model) return;
      if (!window.confirm('Remove ' + model.name + ' (' + model.size_text + ') from disk?\n\n' + (model.path || '') + '\n\nThis frees space. You can download it again later.')) return;
      try {
        const result = await api('/api/speech/remove', { method: 'POST', body: { model: model.id } });
        note(result.message || (model.name + ' removed.'));
      } catch (error) { note(error.message, 'error'); }
      await refresh(true);
    } else if (action === 'model-download') {
      const id = target.dataset.model;
      const quant = target.dataset.quant;
      const model = modelById(id);
      target.disabled = true;
      try {
        await api('/api/models/' + encodeURIComponent(id) + '/download', { method: 'POST', body: { quant: quant || null } });
        note('Downloading ' + (model ? model.name : id) + (quant ? ' — ' + quant : '') + '. Progress is shown in the Model checker.');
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
    const kvCacheType = $('eng-kv-cache').value;
    const gpuLayersRaw = $('eng-gpu-layers').value.trim();
    const body = {
      port: port,
      context_tokens: context,
      threads: threadsRaw === '' ? null : parseInt(threadsRaw, 10),
      gpu_device: gpuRaw === '' ? null : gpuRaw,
      kv_cache_type: kvCacheType,
      gpu_layers: gpuLayersRaw === '' ? null : parseInt(gpuLayersRaw, 10)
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
  $('echo-jobs').addEventListener('click', (event) => {
    const button = event.target.closest('[data-echo-undo]');
    if (!button) return;
    button.disabled = true;
    undoEchoJob(Number(button.dataset.echoUndo));
  });
  $('startup-enabled').addEventListener('change', onStartupToggle);
  $('quiet-enabled').addEventListener('change', saveQuietHours);
  $('quiet-save').addEventListener('click', saveQuietHours);
  $('about-update-btn').addEventListener('click', checkForUpdates);
  $('watchdog-enabled').addEventListener('change', async (event) => {
    const box = event.target;
    box.disabled = true;
    try {
      const result = await api('/api/engine/watchdog', { method: 'POST', body: { enabled: !!box.checked } });
      note(result.message || 'Engine crash watchdog saved.');
    } catch (error) {
      box.checked = !box.checked;
      note(error.message, 'error');
    } finally {
      box.disabled = false;
    }
    await refresh(true);
  });
  $('pet-enabled').addEventListener('change', savePetSettings);
  $('pet-reactions').addEventListener('change', savePetSettings);
  $('pet-size').addEventListener('change', savePetSettings);
  $('pet-save').addEventListener('click', savePetSettings);
  $('pet-choices').addEventListener('change', (event) => {
    const radio = event.target.closest ? event.target.closest('input[name="pet-choice"]') : null;
    if (!radio) return;
    document.querySelectorAll('.pet-card').forEach((card) => {
      card.classList.toggle('selected', card.dataset.pet === radio.value);
    });
    savePetSettings();
  });
  $('setup-engines').addEventListener('change', (event) => {
    const radio = event.target.closest ? event.target.closest('input[name="setup-engine"]') : null;
    if (!radio) return;
    setup.selectedEngine = radio.value;
    document.querySelectorAll('[data-setup-engine]').forEach((card) => {
      card.classList.toggle('selected', card.dataset.setupEngine === setup.selectedEngine);
    });
  });
  $('setup-models').addEventListener('change', (event) => {
    const radio = event.target.closest ? event.target.closest('input[name="setup-model"]') : null;
    if (!radio) return;
    selectSetupModel(radio.value);
    document.querySelectorAll('[data-setup-model]').forEach((card) => {
      card.classList.toggle('selected', card.dataset.setupModel === setup.selected);
    });
  });
  $('setup-quants').addEventListener('change', (event) => {
    const radio = event.target.closest ? event.target.closest('input[name="setup-quant"]') : null;
    if (!radio) return;
    setup.selectedQuant = radio.value;
    document.querySelectorAll('[data-setup-quant]').forEach((card) => {
      card.classList.toggle('selected', card.dataset.setupQuant === setup.selectedQuant);
    });
  });
  $('setup-speech-btn').addEventListener('click', async () => {
    const btn = $('setup-speech-btn');
    btn.disabled = true;
    btn.textContent = 'Starting download…';
    try {
      await api('/api/speech/cohere-transcribe-2-nano/download', { method: 'POST' });
      $('setup-speech-note').textContent = 'Download started. You can close this window; progress and the chosen model are in Settings in Brain → Listening. Until the download finishes, JARVIS listens with TinyASR.';
      btn.textContent = 'Download started';
      note('Downloading Cohere Transcribe 2 Nano. Progress is shown in Listening.');
    } catch (error) {
      btn.disabled = false;
      btn.textContent = 'Try again';
      $('setup-speech-note').textContent = error.message;
    }
    await refresh(true);
  });
  $('setup-next').addEventListener('click', setupNext);
  $('setup-back').addEventListener('click', setupBack);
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
    else if (setup.step === 'engine' || setup.step === 'model' || setup.step === 'quant') skipSetup();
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
