<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { gib, temperature, type HardwareReport, type TelemetrySample } from './hardware';
  import { generate, getLibrary, getRuntime, type Library, type Message, type Profile, type Runtime, type Stats } from './inference';

  type Page = 'dashboard' | 'diagnostics' | 'resources' | 'chat' | 'models' | 'monitoring';
  let { page, report, history, navigate }: { page: Page; report: HardwareReport | undefined;
    history: TelemetrySample[]; navigate: (page: Page) => void } = $props();
  let runtime = $state<Runtime>();
  let catalog = $state<Library>();
  let path = $state('');
  let context = $state(768);
  let target = $state('');
  let outputLimit = $state(96);
  let commandBusy = $state(false);
  let chatBusy = $state(false);
  let consent = $state(false);
  let removeConsent = $state(false);
  let error = $state('');
  let runtimeError = $state('');
  let draft = $state('');
  let turns = $state<Message[]>([]);
  let partial = $state('');
  let result = $state<Stats>();
  let skipped = $state(false);
  let welcome = $state(false);
  let started = $state(false);
  const steps = [
    { page: 'diagnostics', label: 'Review this PC' },
    { page: 'resources', label: 'Allow resources' },
    { page: 'models', label: 'Load the model' },
    { page: 'monitoring', label: 'Benchmark or skip' },
    { page: 'chat', label: 'Start chatting' },
  ] as const;

  async function refreshLibrary(initial = false) {
    catalog = await getLibrary();
    if (initial || !path) {
      path = catalog.localPath;
      context = catalog.defaultContext;
    }
  }

  async function command(name: string, args?: Record<string, unknown>, finished?: (value: unknown) => void) {
    if (commandBusy) return;
    commandBusy = true;
    error = '';
    try {
      const value = await invoke(name, args);
      finished?.(value);
      runtime = await getRuntime();
    } catch (failure) {
      error = String(failure);
      try { runtime = await getRuntime(); } catch { /* polling reports connectivity */ }
    } finally {
      commandBusy = false;
    }
  }

  async function options(profile: Profile, offline: boolean) {
    try {
      await invoke('runtime_preferences', { profile, offline });
      runtime = await getRuntime();
    } catch (failure) {
      error = String(failure);
    }
  }

  async function send(event: SubmitEvent) {
    event.preventDefault();
    if (chatBusy || !draft.trim() || runtime?.worker !== 'ready') return;
    chatBusy = true;
    error = '';
    partial = '';
    result = undefined;
    const user: Message = { role: 'user', content: draft.trim() };
    const submitted = [...$state.snapshot(turns), user];
    try {
      result = await generate(submitted, outputLimit, (chunk) => { partial += chunk; });
      if (partial.trim()) {
        turns = [...submitted, { role: 'assistant', content: partial }];
        draft = '';
      } else if (result.finish !== 'cancelled') {
        error = 'The model ended the turn without a reply.';
      }
      partial = '';
    } catch (failure) {
      error = String(failure);
      if (partial.trim()) {
        turns = [...submitted, { role: 'assistant', content: partial }];
        draft = '';
        partial = '';
      }
    } finally {
      chatBusy = false;
    }
  }

  function startGuide() {
    started = true;
    welcome = false;
    navigate('diagnostics');
  }

  function finishGuide() {
    started = false;
    localStorage.setItem('alir.onboarding.complete', '1');
  }

  onMount(() => {
    welcome = localStorage.getItem('alir.onboarding.complete') !== '1';
    let active = true;
    let timer: number | undefined;
    async function poll() {
      try {
        const view = await getRuntime();
        if (active) {
          runtime = view;
          runtimeError = '';
        }
      } catch (failure) {
        if (active) runtimeError = String(failure);
      } finally {
        if (active) timer = window.setTimeout(() => { void poll(); }, 800);
      }
    }
    void refreshLibrary(true).catch((failure) => { error = String(failure); });
    void poll();
    return () => { active = false; window.clearTimeout(timer); };
  });
</script>

{#if welcome}
  <section aria-label="Get started">
    <h2>Set up local inference</h2>
    <p>ALIR keeps prompts, responses, and hardware information on this PC. It asks before downloading a model and starts with resource permissions off.</p>
    <div class="actions">
      <button onclick={startGuide}>Start setup</button>
      <button class="secondary" onclick={() => { welcome = false; finishGuide(); }}>Skip setup</button>
    </div>
  </section>
{/if}
{#if started}
  <nav class="steps" aria-label="Setup steps">
    {#each steps as step (step.page)}
      <button class={{ secondary: page !== step.page }} onclick={() => navigate(step.page)}>{step.label}</button>
    {/each}
    <button class="secondary" onclick={finishGuide}>Finish setup</button>
  </nav>
{/if}

{#if page === 'dashboard' && runtime}
  <section aria-label="Runtime">
    <h2>Local model</h2>
    <p class="status" role="status">Worker {runtime.worker} · Safety {runtime.safety} · Effective profile {runtime.effectiveProfile}</p>
    {#if runtime.context}
      <p>{catalog?.entry.name} · {runtime.context} token context · {runtime.memoryLimitMib} MiB process commit cap</p>
    {/if}
    <div class="actions">
      <button onclick={() => navigate(runtime?.worker === 'ready' ? 'chat' : 'models')}>{runtime.worker === 'ready' ? 'Open chat' : 'Open model library'}</button>
    </div>
  </section>
{/if}

{#if page === 'models'}
  <h1>Model Library</h1>
  {#if catalog}
    <section aria-label="Model">
      <h2>{catalog.entry.name}</h2>
      <p>{catalog.entry.architecture} · {catalog.entry.quantization} · {Math.round(catalog.entry.modelBytes / 1024 ** 2)} MiB on disk</p>
      <p class="muted">Catalog v{catalog.catalogVersion} · SHA-256 is checked before load.</p>
      <form onsubmit={(event) => { event.preventDefault(); void command('load_local_model', { path, context, adapterId: target || null }); }}>
        <label>Model file <input bind:value={path} required placeholder="Full path to the GGUF file" /></label>
        <div class="actions">
          <label>Context tokens <input type="number" required min="256" max="4096" step="1" bind:value={context} /></label>
          <label>Device
            <select bind:value={target}>
              <option value="">CPU</option>
              {#each report?.adapters ?? [] as adapter (adapter.id)}
                <option value={adapter.id} disabled={adapter.software || !catalog.cudaBuilt || adapter.vendorId !== 0x10de}>
                  {adapter.name}{adapter.vendorId !== 0x10de || !catalog.cudaBuilt ? ' (unsupported)' : ''}
                </option>
              {/each}
            </select>
          </label>
        </div>
        <p class="muted">Estimated memory for {catalog.defaultContext} tokens is {catalog.estimatedRamMib} MiB. Load checks the chosen context and current resource headroom.</p>
        <div class="actions">
          <button type="submit" disabled={commandBusy || chatBusy}>{runtime?.worker === 'stopped' ? 'Reload model' : 'Load model'}</button>
          <button type="button" class="secondary" disabled={commandBusy || !runtime?.context || chatBusy} onclick={() => { void command('unload_local_model'); }}>Unload</button>
        </div>
      </form>
    </section>
    <section aria-label="Downloads">
      <h2>Managed model copy</h2>
      <label class="toggle"><input type="checkbox" checked={runtime?.offline ?? true} onchange={(event) => { void options(runtime?.profile ?? 'balanced', event.currentTarget.checked); }} /> Offline mode</label>
      <label class="toggle"><input type="checkbox" bind:checked={consent} /> Allow this model download from Hugging Face</label>
      <div class="actions">
        <button disabled={commandBusy || !consent || runtime?.offline !== false} onclick={() => {
          void command('download_catalog_model', { consent }, (value) => {
            path = String(value);
            consent = false;
            void refreshLibrary().catch((failure) => { error = String(failure); });
          });
        }}>Download</button>
        {#if catalog.managedModel}
          <label class="toggle"><input type="checkbox" bind:checked={removeConsent} /> Remove the managed copy</label>
          <button class="secondary" disabled={commandBusy || !removeConsent || !!runtime?.context} onclick={() => {
            void command('remove_catalog_model', { consent: removeConsent }, () => {
              removeConsent = false;
              path = '';
              void refreshLibrary().catch((failure) => { error = String(failure); });
            });
          }}>Remove</button>
        {/if}
      </div>
    </section>
  {/if}
{/if}

{#if page === 'chat'}
  <h1>Chat Workspace</h1>
  <p class="muted">{runtime?.context ? `${catalog?.entry.name ?? 'Local model'} · ${runtime.context} token context` : 'Load a local model to start a chat.'}</p>
  {#if !runtime?.context}<button onclick={() => navigate('models')}>Open Model Library</button>{/if}
  {#if turns.length || partial}
    <section class="conversation" aria-label="Conversation" aria-busy={chatBusy}>
      {#each turns as turn}
        <article class={{ user: turn.role === 'user' }}>
          <strong>{turn.role === 'user' ? 'You' : 'ALIR'}</strong>
          <p>{turn.content}</p>
        </article>
      {/each}
      {#if partial}<article><strong>ALIR</strong><p>{partial}</p></article>{/if}
    </section>
  {/if}
  <form onsubmit={send}>
    <label>Your message <textarea rows="4" maxlength="16000" bind:value={draft} required disabled={chatBusy}></textarea></label>
    <div class="actions">
      <button type="submit" disabled={chatBusy || runtime?.worker !== 'ready' || runtime.safety !== 'normal'}>Send</button>
      <button type="button" class="secondary" disabled={!chatBusy} onclick={() => { void command('stop_generation'); }}>Stop</button>
      <button type="button" class="secondary" disabled={chatBusy || turns.length < 2} onclick={() => { turns = turns.slice(2); error = ''; }}>Trim oldest turn</button>
      <button type="button" class="secondary" disabled={chatBusy || !turns.length} onclick={() => { turns = []; result = undefined; error = ''; }}>New chat</button>
    </div>
    <label>Output token limit <input type="number" min="1" max="512" required bind:value={outputLimit} /></label>
  </form>
  {#if chatBusy}<p role="status">Generating locally…</p>{/if}
  {#if result}
    <p role="status">{result.promptTokens} prompt tokens · {result.generatedTokens} generated ·
      {result.timeToFirstTokenMs ?? '—'} ms to first token · {result.tokensPerSecond.toFixed(1)} tokens/s{result.finish === 'cancelled' ? ' · Cancelled' : ''}</p>
  {/if}
{/if}

{#if page === 'monitoring'}
  <h1>Monitoring</h1>
  <section aria-label="System telemetry">
    <h2>CPU usage · past 60 samples</h2>
    <div class="history" role="img" aria-label="CPU history in chronological order">
      {#each history as sample (sample.timestampMs)}
        <meter min="0" max="100" value={sample.cpuPercent.confidence === 'Valid' ? sample.cpuPercent.value ?? 0 : 0} title={sample.cpuPercent.confidence === 'Valid' ? `${sample.cpuPercent.value?.toFixed(0)}%` : sample.cpuPercent.confidence}></meter>
      {/each}
    </div>
    <p>System RAM available {gib(history[history.length - 1]?.memory.value?.availableBytes)}</p>
    {#each report?.adapters ?? [] as adapter (adapter.id)}
      <p>{adapter.name} · {gib(adapter.dedicatedBytes)} dedicated · {gib(adapter.sharedBytes)} shared · Temperature {temperature(adapter.temperatureC)}</p>
    {/each}
  </section>
  <section aria-label="Adaptive control">
    <h2>Adaptive control</h2>
    <label>Profile on next load
      <select value={runtime?.profile ?? 'balanced'} onchange={(event) => { void options(event.currentTarget.value as Profile, runtime?.offline ?? true); }}>
        <option value="eco">Eco</option><option value="balanced">Balanced</option><option value="performance">Performance</option>
      </select>
    </label>
    <p>Effective profile {runtime?.effectiveProfile ?? 'unavailable'} · Safety {runtime?.safety ?? 'unavailable'}</p>
    {#if runtime?.actionLog.length}
      <ul class="log">{#each runtime.actionLog as action}<li>{new Date(action.timestampMs).toLocaleTimeString()} · {action.reason}</li>{/each}</ul>
    {/if}
  </section>
  <section aria-label="Local benchmark">
    <h2>Local benchmark</h2>
    <div class="actions">
      <button disabled={commandBusy || chatBusy || runtime?.worker !== 'ready'} onclick={() => { skipped = false; void command('benchmark_model'); }}>Run benchmark</button>
      <button class="secondary" onclick={() => { skipped = true; if (started) navigate('chat'); }}>Skip benchmark</button>
    </div>
    {#if runtime?.benchmark && !skipped}
      <p>{runtime.benchmark.tokensPerSecond.toFixed(1)} tokens/s · {runtime.benchmark.timeToFirstTokenMs ?? '—'} ms to first token · {runtime.loadMs ?? '—'} ms to load · {runtime.benchmark.peakWorkerCommitMib ?? '—'} MiB peak worker commit</p>
    {:else}<p class="muted">Unbenchmarked</p>{/if}
  </section>
{/if}
{#if runtimeError}<p role="status" class="warning">{runtimeError}</p>{/if}
{#if error && ['models', 'chat', 'monitoring'].includes(page)}<p role="alert" class="warning">{error}</p>{/if}

<style>
  h1 { margin: 0; font-size: 28px; }
  h2 { margin: 0; font-size: 18px; }
  p { line-height: 1.5; }
  section { padding: 18px; margin: 16px 0; border: 1px solid #27364a; border-radius: 12px; background: #101827; }
  .steps, .actions { display: flex; flex-wrap: wrap; align-items: end; gap: 8px; margin: 12px 0; }
  label:not(.toggle) { display: grid; gap: 5px; margin-top: 10px; }
  .toggle { display: flex; align-items: center; gap: 6px; margin: 10px 0; }
  input:not([type=checkbox]), textarea, select { width: 100%; background: #090d16; color: #e2e8f0; border: 1px solid #3b4d67; border-radius: 6px; padding: 8px; font: inherit; }
  input[type=number] { width: 120px; }
  button { background: #2563eb; color: #fff; font: inherit; border: 0; border-radius: 6px; padding: 8px 12px; }
  button.secondary { background: #263850; }
  button:disabled { opacity: .6; }
  .warning { color: #fbbf24; overflow-wrap: anywhere; }
  .status, .muted, .log { color: #a9b8cf; }
  .conversation { display: grid; gap: 12px; }
  article { background: #162034; border-radius: 8px; padding: 12px; }
  article.user { background: #142846; }
  article p { white-space: pre-wrap; overflow-wrap: anywhere; margin: 5px 0 0; }
  .history { display: grid; grid-template-columns: repeat(auto-fit, minmax(34px, 1fr)); gap: 3px; padding-top: 8px; }
  meter { width: 100%; }
</style>
