<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { gib, readTelemetry, scanHardware, temperature, type HardwareReport, type TelemetrySample } from './hardware';
  import ResourcePanel from './ResourcePanel.svelte';
  import RuntimePanels from './RuntimePanels.svelte';
  import ProjectPanel from './ProjectPanel.svelte';
  import type { Attachment } from './attachments';

  let status = $state('Connecting to the worker…');
  let failure = $state(false);
  let checking = $state(false);
  let page = $state<'dashboard' | 'diagnostics' | 'resources' | 'chat' | 'models' | 'monitoring' | 'projects'>('dashboard');
  let projectAttachment = $state<Attachment>();
  let report = $state<HardwareReport>();
  let telemetry = $state<TelemetrySample>();
  let history = $state<TelemetrySample[]>([]);
  let diagnosticsError = $state('');
  let telemetryError = $state('');
  let scanning = $state(false);
  let exportConsent = $state(false);
  let exportStatus = $state('');
  let exporting = $state(false);
  let memory = $derived(telemetry?.memory.confidence === 'Valid' ? telemetry.memory.value : null);
  let cpu = $derived(telemetry?.cpuPercent.confidence === 'Valid' ? telemetry.cpuPercent.value : null);

  async function scan() {
    scanning = true;
    diagnosticsError = '';
    try {
      report = await scanHardware();
      if (!telemetry) telemetry = report.telemetry;
    } catch (error) {
      diagnosticsError = String(error);
    } finally {
      scanning = false;
    }
  }

  async function exportDiagnostics() {
    exporting = true;
    exportStatus = '';
    try {
      const path = await invoke<string>('export_diagnostics', { consent: exportConsent });
      exportStatus = `Saved locally to ${path}`;
      exportConsent = false;
    } catch (error) {
      exportStatus = String(error);
    } finally {
      exporting = false;
    }
  }

  async function connect() {
    checking = true;
    failure = false;
    status = 'Connecting to the worker…';
    try {
      await invoke<void>('probe_worker');
      status = 'Worker connection check passed';
    } catch (error) {
      failure = true;
      status = `Stopped — ${String(error)}`;
    } finally {
      checking = false;
    }
  }

  onMount(() => {
    let active = true;
    let timer: number | undefined;
    async function update() {
      try {
        const samples = await readTelemetry();
        if (active) {
          telemetry = samples[samples.length - 1];
          history = samples;
          telemetryError = '';
        }
      } catch (error) {
        if (active) {
          telemetry = undefined;
          telemetryError = String(error);
        }
      } finally {
        if (active) timer = window.setTimeout(() => { void update(); }, 1000);
      }
    }
    void connect();
    void scan();
    void update();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  });
</script>

<div class="shell">
  <aside aria-label="Application">
    <div class="brand"><span class="mark" aria-hidden="true">A</span> ALIR</div>
    <nav aria-label="Panels">
      <button class={{ active: page === 'dashboard' }} aria-current={page === 'dashboard' ? 'page' : undefined} onclick={() => { page = 'dashboard'; }}>Dashboard</button>
      <button class={{ active: page === 'chat' }} aria-current={page === 'chat' ? 'page' : undefined} onclick={() => { page = 'chat'; }}>Chat Workspace</button>
      <button class={{ active: page === 'projects' }} aria-current={page === 'projects' ? 'page' : undefined} onclick={() => { page = 'projects'; }}>Projects</button>
      <button class={{ active: page === 'models' }} aria-current={page === 'models' ? 'page' : undefined} onclick={() => { page = 'models'; }}>Model Library</button>
      <button class={{ active: page === 'resources' }} aria-current={page === 'resources' ? 'page' : undefined} onclick={() => { page = 'resources'; }}>Resource Control</button>
      <button class={{ active: page === 'monitoring' }} aria-current={page === 'monitoring' ? 'page' : undefined} onclick={() => { page = 'monitoring'; }}>Monitoring</button>
      <button class={{ active: page === 'diagnostics' }} aria-current={page === 'diagnostics' ? 'page' : undefined} onclick={() => { page = 'diagnostics'; }}>About & Diagnostics</button>
    </nav>
  </aside>
  <main>
    {#if page === 'dashboard'}
      <h1>Dashboard</h1>
      <p class="intro">Adaptive Local AI Runtime</p>
      <section aria-labelledby="worker">
        <h2 id="worker">Inference worker</h2>
        <p class={{ failure }} role="status">{status}</p>
        <button onclick={connect} disabled={checking}>Check worker connection</button>
      </section>
      <div class="cards">
        <section aria-labelledby="cpu">
          <h2 id="cpu">CPU</h2>
          <p>{cpu == null ? (telemetry?.cpuPercent.confidence ?? 'Unavailable') : `${cpu.toFixed(1)}% used`}</p>
          {#if cpu != null}<meter aria-label="CPU usage" min="0" max="100" value={cpu}></meter>{/if}
          <p class="muted">Temperature {temperature(telemetry?.cpuTemperatureC)}</p>
        </section>
        <section aria-labelledby="ram">
          <h2 id="ram">System RAM</h2>
          <p>{memory ? `${gib(memory.availableBytes)} available of ${gib(memory.totalBytes)}` : (telemetry?.memory.confidence ?? 'Unavailable')}</p>
          {#if memory}<meter aria-label="RAM usage" min="0" max={memory.totalBytes} value={memory.totalBytes - memory.availableBytes}></meter>{/if}
        </section>
      </div>
      {#if telemetryError}<p class="failure" role="status">{telemetryError}</p>{/if}
    {:else if page === 'resources'}
      {#if scanning && !report}
        <p role="status">Scanning hardware…</p>
      {:else}
        <ResourcePanel adapters={report?.adapters ?? null} logicalProcessors={report?.logicalProcessors ?? null} />
      {/if}
    {:else if page === 'diagnostics'}
      <h1>About & Diagnostics</h1>
      <p class="intro">Windows hardware and sensor availability</p>
      <button onclick={scan} disabled={scanning}>{scanning ? 'Scanning…' : 'Rescan hardware'}</button>
      <section aria-label="Local diagnostic export">
        <label><input type="checkbox" bind:checked={exportConsent} /> Save a hardware summary on this PC</label>
        <p class="muted">The summary omits prompts, model paths, and adapter instance identifiers.</p>
        <button onclick={exportDiagnostics} disabled={!exportConsent || exporting}>Export diagnostics</button>
        {#if exportStatus}<p role="status">{exportStatus}</p>{/if}
      </section>
      {#if diagnosticsError}<p class="failure" role="status">{diagnosticsError}</p>{/if}
      {#if report}
        <section aria-labelledby="system">
          <h2 id="system">System</h2>
          <dl>
            <dt>Operating system</dt><dd>{report.os} · {report.architecture}</dd>
            <dt>Processor</dt><dd>{report.cpu}</dd>
            <dt>Logical processors</dt><dd>{report.logicalProcessors ?? 'Unavailable'}</dd>
            <dt>Instruction sets</dt><dd>{report.instructionSets.join(', ') || 'Unavailable'}</dd>
            <dt>CPU temperature</dt><dd>{temperature(telemetry?.cpuTemperatureC)}</dd>
            <dt>Physical memory</dt><dd>{gib(memory?.totalBytes)}</dd>
            <dt>Storage available</dt><dd>{gib(report.storageAvailableBytes)}</dd>
            <dt>Last scan</dt><dd>{new Date(report.timestampMs).toLocaleTimeString()}</dd>
          </dl>
        </section>
        <section aria-labelledby="graphics">
          <h2 id="graphics">Graphics adapters</h2>
          {#if report.adapters === null}
            <p class="failure">{report.adapterError ?? 'Unavailable'}</p>
          {:else if report.adapters.length === 0}
            <p>No adapters detected.</p>
          {:else}
            {#each report.adapters as adapter (adapter.id)}
              <article>
                <h3>{adapter.name}</h3>
                <dl>
                  <dt>Adapter</dt><dd>{adapter.software ? 'Software renderer' : 'Hardware'} · {adapter.vendorId.toString(16)}:{adapter.deviceId.toString(16)}</dd>
                  <dt>Dedicated video memory</dt><dd>{gib(adapter.dedicatedBytes)}</dd>
                  <dt>Shared system memory</dt><dd>{gib(adapter.sharedBytes)}</dd>
                  <dt>Temperature</dt><dd>{temperature(adapter.temperatureC)}</dd>
                </dl>
              </article>
            {/each}
          {/if}
        </section>
      {/if}
    {/if}
    <ProjectPanel visible={page === 'projects'} onAttach={(file) => { projectAttachment = file; page = 'chat'; }} />
    <RuntimePanels {page} {report} {history} {projectAttachment} navigate={(next) => { page = next; }} />
  </main>
</div>

<style>
  :global(*) { box-sizing: border-box; }
  :global(body) { margin: 0; background: #090d16; color: #e2e8f0; font: 15px system-ui, sans-serif; }
  .shell { display: grid; grid-template-columns: 215px minmax(0, 1fr); min-height: 100vh; }
  aside { background: #0b1120; border-right: 1px solid #263348; }
  .brand { display: flex; gap: 10px; align-items: center; padding: 24px; font-weight: 700; }
  .mark { display: grid; place-items: center; width: 26px; height: 26px; background: #2563eb; color: #fff; border-radius: 6px; }
  nav { display: grid; }
  nav button { padding: 12px 20px; border-left: 3px solid transparent; border-radius: 0; background: transparent; color: #c5d2e6; text-align: left; }
  nav button.active { border-color: #3b82f6; background: #142846; color: #93c5fd; }
  main { padding: 32px; max-width: 1150px; }
  h1 { margin: 0; font-size: 28px; }
  h2 { margin: 0; font-size: 18px; }
  .intro { color: #a9b8cf; margin: 6px 0 28px; }
  section { border: 1px solid #27364a; border-radius: 12px; background: #101827; padding: 22px; margin-top: 16px; }
  .cards { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }
  meter { width: 100%; }
  .muted { color: #a9b8cf; }
  dl { display: grid; grid-template-columns: minmax(130px, 1fr) 2fr; gap: 8px 16px; }
  dt { color: #a9b8cf; }
  dd { margin: 0; overflow-wrap: anywhere; }
  article + article { border-top: 1px solid #27364a; }
  .failure { color: #fbbf24; }
  button { background: #2563eb; color: #fff; font: inherit; border: 0; border-radius: 6px; padding: 8px 12px; }
  button:disabled { opacity: .6; }
</style>
