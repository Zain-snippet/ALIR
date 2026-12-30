<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { gib, type Adapter } from './hardware';

  interface GpuPermission {
    adapterId: string;
    allowed: boolean;
    budgetMib: number;
    computePercent: number | null;
  }

  interface Permissions {
    cpu: { allowed: boolean; maxThreads: number };
    ram: { allowed: boolean; budgetMib: number; reserveMib: number };
    gpus: GpuPermission[];
  }

  interface ResourceView {
    permissions: Permissions;
    loadError: string | null;
  }

  let { adapters, logicalProcessors }: { adapters: Adapter[] | null; logicalProcessors: number | null } = $props();
  let saved = $state<Permissions>();
  let draft = $state<Permissions>();
  let loading = $state(true);
  let saving = $state(false);
  let storageError = $state(false);
  let error = $state('');
  let notice = $state('');
  let changed = $derived(saved !== undefined && JSON.stringify(draft) !== JSON.stringify(saved));
  let adaptersById = $derived(new Map(adapters?.map((adapter) => [adapter.id, adapter])));

  function loadDraft(permissions: Permissions) {
    const gpus = (adapters ?? []).filter((adapter) => !adapter.software).map((adapter) => {
      const previous = permissions.gpus.find((gpu) => gpu.adapterId === adapter.id);
      return previous ?? { adapterId: adapter.id, allowed: false, budgetMib: 128, computePercent: null };
    });
    const settings = { ...permissions, gpus };
    saved = structuredClone(settings);
    draft = structuredClone(settings);
  }

  async function refresh() {
    loading = true;
    error = '';
    try {
      const result = await invoke<ResourceView>('resource_permissions');
      loadDraft(result.permissions);
      storageError = result.loadError !== null;
      error = result.loadError ?? '';
    } catch (failure) {
      error = String(failure);
    } finally {
      loading = false;
    }
  }

  async function apply(event: SubmitEvent) {
    event.preventDefault();
    if (!draft || !changed) return;
    saving = true;
    error = '';
    notice = '';
    try {
      const permissions = $state.snapshot(draft);
      const result = await invoke<ResourceView>('apply_resource_permissions', { permissions });
      loadDraft(result.permissions);
      notice = 'Resource settings saved.';
    } catch (failure) {
      error = String(failure);
    } finally {
      saving = false;
    }
  }

  onMount(() => { void refresh(); });
</script>

<h1>Resource Control</h1>
<p class="intro">CPU, system RAM, and individual graphics adapter permissions.</p>
{#if loading}<p role="status">Reading resource settings…</p>{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if draft}
  <form onsubmit={apply}>
    <fieldset disabled={saving || storageError}>
      <legend>CPU</legend>
      <label><input type="checkbox" bind:checked={draft.cpu.allowed} /> Allow CPU inference</label>
      <label>Maximum CPU threads <input type="number" min="1" max={logicalProcessors ?? undefined} step="1" required bind:value={draft.cpu.maxThreads} /></label>
      <p>The runtime applies the allowed thread ceiling at model load. This setting does not cap the CPU percentage.</p>
    </fieldset>
    <fieldset disabled={saving || storageError}>
      <legend>System RAM</legend>
      <label><input type="checkbox" bind:checked={draft.ram.allowed} /> Allow model memory</label>
      <label>Budget (MiB) <input type="number" min="1" step="1" required bind:value={draft.ram.budgetMib} /></label>
      <label>Reserve (MiB) <input type="number" min="0" step="1" required bind:value={draft.ram.reserveMib} /></label>
      <p>Windows enforces the model worker’s committed memory limit.</p>
    </fieldset>
    {#each draft.gpus as gpu (gpu.adapterId)}
      <fieldset disabled={saving || storageError}>
        <legend>{adaptersById.get(gpu.adapterId)?.name ?? 'Unavailable adapter'}</legend>
        <p>{gib(adaptersById.get(gpu.adapterId)?.dedicatedBytes)} dedicated · {gib(adaptersById.get(gpu.adapterId)?.sharedBytes)} shared</p>
        <label><input type="checkbox" bind:checked={gpu.allowed} /> Allow this GPU for this session</label>
        <label>Memory budget (MiB) <input type="number" min="1" step="1" required bind:value={gpu.budgetMib} /></label>
        <label>Compute target (%) <input type="number" min="1" max="100" step="1" value={gpu.computePercent ?? ''} oninput={(event) => {
          const value = event.currentTarget.valueAsNumber;
          gpu.computePercent = Number.isNaN(value) ? null : value;
        }} /></label>
        <p>CUDA builds check dedicated memory before load and monitor it during generation. Compute targets are unsupported.</p>
      </fieldset>
    {/each}
    {#if adapters === null}<p>GPU inventory is unavailable.</p>{/if}
    <div class="actions">
      <button type="submit" disabled={saving || !changed || storageError}>Apply</button>
      <button type="button" disabled={saving || !changed} onclick={() => { if (saved) draft = $state.snapshot(saved); error = ''; }}>Reset changes</button>
      <span role="status">{changed ? 'Unsaved changes' : notice}</span>
    </div>
  </form>
{/if}

<style>
  h1 { margin: 0; font-size: 28px; }
  .intro, fieldset p { color: #a9b8cf; }
  .error { color: #fbbf24; }
  fieldset { margin: 20px 0; border: 1px solid #27364a; border-radius: 10px; background: #101827; padding: 14px 20px; }
  legend { padding: 0 7px; font-weight: 600; }
  label { display: flex; align-items: center; gap: 12px; margin: 12px 0; }
  input { accent-color: #60a5fa; }
  input[type=number] { background: #090d16; color: #e2e8f0; border: 1px solid #3b4d67; border-radius: 6px; padding: 6px; width: 100px; }
  button { background: #2563eb; color: #fff; font: inherit; border: 0; border-radius: 6px; padding: 8px 12px; }
  button:disabled { opacity: .6; }
  button[type=button] { background: #263850; }
  .actions { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; }
</style>
