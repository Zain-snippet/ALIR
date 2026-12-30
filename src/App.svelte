<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';

  let status = $state('Connecting to the worker…');
  let failure = $state(false);
  let checking = $state(false);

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

  onMount(() => { void connect(); });
</script>

<div class="shell">
  <aside aria-label="Application">
    <div class="brand"><span class="mark" aria-hidden="true">A</span> ALIR</div>
    <div class="nav">Dashboard</div>
  </aside>
  <main>
    <h1>Dashboard</h1>
    <p class="intro">Adaptive Local AI Runtime</p>
    <section aria-labelledby="worker">
      <h2 id="worker">Inference worker</h2>
      <p class={{ failure }} role="status">{status}</p>
      <button onclick={connect} disabled={checking}>Check worker connection</button>
    </section>
  </main>
</div>

<style>
  :global(*) { box-sizing: border-box; }
  :global(body) { margin: 0; background: #090d16; color: #e2e8f0; font: 15px system-ui, sans-serif; }
  .shell { display: grid; grid-template-columns: 215px minmax(0, 1fr); min-height: 100vh; }
  aside { background: #0b1120; border-right: 1px solid #263348; }
  .brand { display: flex; gap: 10px; align-items: center; padding: 24px; font-weight: 700; }
  .mark { display: grid; place-items: center; width: 26px; height: 26px; background: #2563eb; color: #fff; border-radius: 6px; }
  .nav { padding: 12px 24px; border-left: 3px solid #3b82f6; background: #142846; color: #93c5fd; }
  main { padding: 32px; max-width: 1150px; }
  h1 { margin: 0; font-size: 28px; }
  h2 { margin: 0; font-size: 18px; }
  .intro { color: #a9b8cf; margin: 6px 0 28px; }
  section { border: 1px solid #27364a; border-radius: 12px; background: #101827; padding: 22px; }
  .failure { color: #fbbf24; }
  button { background: #2563eb; color: #fff; font: inherit; border: 0; border-radius: 6px; padding: 8px 12px; }
  button:disabled { opacity: .6; }
</style>
