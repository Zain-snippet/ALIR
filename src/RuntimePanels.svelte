<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { gib, temperature, type HardwareReport, type TelemetrySample } from './hardware';
  import { generate, getLibrary, getRuntime, type Library, type Message, type Profile, type Runtime, type Stats } from './inference';
  import { completedTurn, emptyArchive, MAX_TURNS, newChat, removeChat, trimContext, updateChat, type Chat, type ChatArchive } from './chatSessions';

  import { attachmentBytes, MAX_ATTACHMENTS, MAX_ATTACHMENT_BYTES, promptWithAttachments, readAttachment, type Attachment } from './attachments';

  type Page = 'dashboard' | 'diagnostics' | 'resources' | 'chat' | 'models' | 'monitoring' | 'projects';
  let { page, report, history, navigate, projectAttachment }: { page: Page; report: HardwareReport | undefined;
    history: TelemetrySample[]; navigate: (page: Page) => void; projectAttachment?: Attachment } = $props();
  let runtime = $state<Runtime>();
  let catalog = $state<Library>();
  let path = $state('');
  let context = $state(768);
  let target = $state('');
  let splitAdapters = $state<string[]>([]);
  let outputLimit = $state(256);
  let maxOutput = $derived(Math.max(1, (runtime?.context ?? context) - 1));
  let cudaAdapters = $derived((report?.adapters ?? []).filter((adapter) => !adapter.software && adapter.vendorId === 0x10de));
  let commandBusy = $state(false);
  let importingModel = $state(false);
  let chatBusy = $state(false);
  let consent = $state(false);
  let removeConsent = $state(false);
  let error = $state('');
  let runtimeError = $state('');
  let draft = $state('');
  let archive = $state<ChatArchive>(emptyArchive());
  let activeChat = $derived(archive.chats.find((chat) => chat.id === archive.activeId));
  let turns = $derived(activeChat?.messages ?? []);
  let sortedChats = $derived([...archive.chats].sort((a, b) => b.updatedAt - a.updatedAt));
  let drafts = new Map<string, string>();
  let storageError = $state('');
  const unopened = new Set<string>();
  let chatLoading = $state(true);
  let attachmentLoading = $state(false);
  let attachments = $state<Attachment[]>([]);
  let lastProjectFile = '';
  let replyExport = $state('');
  const queuedAttachments = new Map<string | null, Attachment[]>();
  let writeQueue = Promise.resolve();
  let rename = $state(false);
  let title = $state('');
  let confirmDelete = $state(false);
  let pendingPrompt = $state('');
  let partial = $state('');
  let result = $state<Stats>();
  let skipped = $state(false);
  let welcome = $state(false);
  let started = $state(false);
  let libraryRequest = 0;
  const steps = [
    { page: 'diagnostics', label: 'Review this PC' },
    { page: 'resources', label: 'Allow resources' },
    { page: 'models', label: 'Load the model' },
    { page: 'monitoring', label: 'Benchmark or skip' },
    { page: 'chat', label: 'Start chatting' },
  ] as const;

  $effect(() => {
    if (!projectAttachment || projectAttachment.id === lastProjectFile || chatLoading || chatBusy || attachmentLoading) return;
    const next = [...attachments, projectAttachment];
    lastProjectFile = projectAttachment.id;
    if (next.length > MAX_ATTACHMENTS || attachmentBytes(next) > MAX_ATTACHMENT_BYTES) {
      error = 'Remove an attachment before adding this project excerpt.';
      return;
    }
    attachments = next;
  });

  async function exportReply(text: string) {
    replyExport = '';
    try {
      const path = await invoke<string | null>('save_text_as', { name: 'alir-reply.md', text });
      if (path) replyExport = `Saved to ${path}`;
    } catch (failure) { replyExport = String(failure); }
  }

  async function refreshLibrary(initial = false, modelId = catalog?.entry.id) {
    const request = ++libraryRequest;
    const next = await getLibrary(modelId);
    if (request !== libraryRequest) return;
    catalog = next;
    if (initial || !path) {
      path = catalog.localPath;
      context = catalog.defaultContext;
    }
  }

  async function command(name: string, args?: Record<string, unknown>, finished?: (value: unknown) => void | Promise<void>) {
    if (commandBusy) return;
    commandBusy = true;
    error = '';
    try {
      const value = await invoke(name, args);
      await finished?.(value);
      runtime = await getRuntime();
    } catch (failure) {
      error = String(failure);
      try { runtime = await getRuntime(); } catch { /* polling reports connectivity */ }
    } finally {
      commandBusy = false;
    }
  }

  async function selectModel(id: string) {
    target = '';
    splitAdapters = [];
    consent = false;
    removeConsent = false;
    await refreshLibrary(true, id);
  }

  async function changeModel(id: string) {
    commandBusy = true;
    error = '';
    try {
      await selectModel(id);
    } catch (failure) {
      error = String(failure);
    } finally {
      commandBusy = false;
    }
  }

  async function addModel() {
    importingModel = true;
    try {
      await command('import_local_model', undefined, async (id) => {
        if (typeof id === 'string') await selectModel(id);
      });
    } finally {
      importingModel = false;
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

  function saveArchive(next: ChatArchive, changedId?: string) {
    archive = next;
    if (!changedId) return;
    const chat = $state.snapshot(archive.chats.find(({ id }) => id === changedId));
    if (!chat) return;
    writeQueue = writeQueue.then(async () => {
      try {
        await invoke('save_local_chat', { chat });
        storageError = '';
      } catch (failure) {
        storageError = `Could not save “${chat.title}” to its local file. ${String(failure)}`;
      }
    });
  }

  async function selectChat(id: string | null, next = $state.snapshot(archive)) {
    if (chatBusy || attachmentLoading) return;
    chatLoading = true;
    try {
      if (id && unopened.has(id)) {
        const chat = await invoke<Chat>('open_local_chat', { id });
        next = updateChat(next, id, () => chat);
        unopened.delete(id);
      }
      if (archive.activeId) drafts.set(archive.activeId, draft);
      queuedAttachments.set(archive.activeId, $state.snapshot(attachments));
      saveArchive({ ...next, activeId: id });
      localStorage.setItem('alir.active-chat', id ?? '');
      draft = id ? (drafts.get(id) ?? '') : '';
      attachments = queuedAttachments.get(id) ?? [];
      result = undefined;
      error = '';
      rename = false;
      confirmDelete = false;
    } catch (failure) {
      error = String(failure);
    } finally {
      chatLoading = false;
    }
  }

  async function loadChats() {
    try {
      const records = await invoke<Pick<Chat, 'id' | 'title' | 'updatedAt'>[]>('list_local_chats');
      const chats = records.map(({ id, title, updatedAt }) => {
        unopened.add(id);
        return { id, title, updatedAt, messages: [], contextStart: 0 };
      });
      const remembered = localStorage.getItem('alir.active-chat');
      const id = chats.find(({ id }) => id === remembered)?.id ?? chats[0]?.id ?? null;
      archive = { version: 1, activeId: null, chats };
      await selectChat(id);
    } catch (failure) {
      storageError = `Could not open saved chat files. ${String(failure)}`;
      chatLoading = false;
    }
  }

  function createChat() {
    try {
      const next = newChat($state.snapshot(archive), crypto.randomUUID(), Date.now());
      void selectChat(next.activeId, next).then(() => {
        if (next.activeId && archive.activeId === next.activeId) saveArchive($state.snapshot(archive), next.activeId);
      });
    } catch (failure) {
      error = String(failure);
    }
  }

  function renameChat(event: SubmitEvent) {
    event.preventDefault();
    const name = title.trim();
    if (!activeChat || !name) return;
    saveArchive(updateChat($state.snapshot(archive), activeChat.id, (chat) => ({ ...chat, title: name })), activeChat.id);
    rename = false;
  }

  async function deleteChat() {
    if (!activeChat || chatLoading || attachmentLoading) return;
    const id = activeChat.id;
    chatLoading = true;
    try {
      await writeQueue;
      await invoke('delete_local_chat', { id });
      const next = removeChat($state.snapshot(archive), id);
      saveArchive({ ...next, activeId: null });
      drafts.delete(id);
      queuedAttachments.delete(id);
      await selectChat(next.activeId);
    } catch (failure) {
      error = String(failure);
    } finally {
      chatLoading = false;
    }
  }

  async function addFiles(event: Event) {
    const picker = event.currentTarget as HTMLInputElement;
    const files = Array.from(picker.files ?? []);
    picker.value = '';
    attachmentLoading = true;
    error = '';
    const issues: string[] = [];
    try {
      for (const file of files) {
        if (attachments.length >= MAX_ATTACHMENTS) {
          issues.push('Attach up to six files per message.');
          break;
        }
        try {
          const attachment = await readAttachment(file);
          const next = [...attachments, attachment];
          if (attachmentBytes(next) > MAX_ATTACHMENT_BYTES) throw new Error('Attachment text exceeds 16 KiB. Choose an excerpt.');
          attachments = next;
        } catch (failure) {
          issues.push(`${file.name}: ${String(failure)}`);
        }
      }
    } finally {
      attachmentLoading = false;
      error = issues.join(' ');
    }
  }

  async function send(event: SubmitEvent) {
    event.preventDefault();
    if (chatBusy || chatLoading || attachmentLoading || (!draft.trim() && !attachments.length) || runtime?.worker !== 'ready') return;
    if (!activeChat) {
      const next = newChat($state.snapshot(archive), crypto.randomUUID(), Date.now());
      saveArchive(next, next.activeId ?? undefined);
    }
    const chat = archive.chats.find(({ id }) => id === archive.activeId);
    if (!chat) return;
    if (chat.messages.length / 2 >= MAX_TURNS) {
      error = 'This chat has reached 500 turns. Start another chat to continue.';
      return;
    }
    chatBusy = true;
    error = '';
    partial = '';
    result = undefined;
    const user: Message = { role: 'user', content: promptWithAttachments(draft.trim() || 'Read the attachments.', attachments) };
    pendingPrompt = user.content;
    const submitted = [...$state.snapshot(turns).slice(Math.max(chat.contextStart, turns.length - 38)), user];
    const chatId = chat.id;
    function keepReply() {
      saveArchive(updateChat($state.snapshot(archive), chatId,
        (saved) => completedTurn(saved, user.content, partial, Date.now())), chatId);
      draft = '';
      attachments = [];
      drafts.delete(chatId);
      queuedAttachments.delete(chatId);
    }
    try {
      result = await generate(submitted, outputLimit, (chunk) => { partial += chunk; });
      if (partial.trim()) {
        keepReply();
      } else if (result.finish !== 'cancelled') {
        error = 'The model ended the turn without a reply.';
      }
      partial = '';
    } catch (failure) {
      error = String(failure);
      if (partial.trim()) {
        keepReply();
        partial = '';
      }
    } finally {
      pendingPrompt = '';
      chatBusy = false;
    }
  }

  function changeSplit(id: string, selected: boolean) {
    splitAdapters = selected ? [...splitAdapters, id] : splitAdapters.filter((adapter) => adapter !== id);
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
    void loadChats();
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
      <p>{runtime.modelName} · {runtime.context} token context · {runtime.memoryLimitMib} MiB process commit cap</p>
    {/if}
    <div class="actions">
      <button onclick={() => navigate(runtime?.worker === 'ready' ? 'chat' : 'models')}>{runtime.worker === 'ready' ? 'Open chat' : 'Open model library'}</button>
    </div>
  </section>
{/if}

{#if page === 'models'}
  <h1>Model Library</h1>
  <div class="actions">
    <button disabled={commandBusy || chatBusy} onclick={addModel}>Add local model</button>
    {#if importingModel}<span role="status">Waiting for a file or checking the selected model…</span>{/if}
  </div>
  <p class="muted">Import compatible Qwen, Llama, Mistral, or Gemma text weights. Safetensors needs its config.json and tokenizer.json in the same folder.</p>
  {#if catalog}
    {#if catalog.importsError}<p role="alert">{catalog.importsError}</p>{/if}
    <section aria-label="Model">
      <label>Model
        <select value={catalog.entry.id} disabled={commandBusy || chatBusy}
          onchange={(event) => { void changeModel(event.currentTarget.value); }}>
          {#each catalog.choices as choice (choice.id)}
            <option value={choice.id}>{choice.name}</option>
          {/each}
        </select>
      </label>
      <h2>{catalog.entry.name}</h2>
      <p>{catalog.entry.architecture} · {catalog.weightFormat === 'gguf' ? `GGUF ${catalog.entry.quantization}` : 'Safetensors'} · {Math.round(catalog.entry.modelBytes / 1024 ** 2)} MiB on disk</p>
      <p class="muted">{catalog.imported ? 'Imported from this PC' : `Catalog v${catalog.catalogVersion}`} · SHA-256 is checked before load.</p>
      <form onsubmit={(event) => {
        event.preventDefault();
        const adapterIds = target === 'split' ? $state.snapshot(splitAdapters) : target ? [target] : [];
        void command('load_local_model', { path, context, adapterIds, modelId: catalog?.entry.id });
      }}>
        <label>Model file <input bind:value={path} readonly={catalog.imported} required placeholder="Full path to the model file" /></label>
        <div class="actions">
          <label>Context tokens <input type="number" required min="256" max={catalog.maxContext} step="1" bind:value={context} /></label>
          <label>Device
            <select bind:value={target}>
              <option value="">CPU</option>
              <option value="split" disabled={!catalog.entry.splitSupported || !catalog.cudaBuilt || cudaAdapters.length < 2}>Split across NVIDIA GPUs</option>
              {#each report?.adapters ?? [] as adapter (adapter.id)}
                <option value={adapter.id} disabled={adapter.software || !catalog.cudaBuilt || adapter.vendorId !== 0x10de}>
                  {adapter.name}{adapter.vendorId !== 0x10de || !catalog.cudaBuilt ? ' (unsupported)' : ''}
                </option>
              {/each}
            </select>
          </label>
        </div>
        {#if target === 'split'}
          <fieldset>
            <legend>GPU order</legend>
            <p>Allow each adapter in Resource Control, then select it here. The first selection holds the token embedding and output projection.</p>
            {#each cudaAdapters as adapter (adapter.id)}
              <label class="toggle">
                <input type="checkbox" checked={splitAdapters.includes(adapter.id)}
                  onchange={(event) => changeSplit(adapter.id, event.currentTarget.checked)} />
                {adapter.name} ({adapter.id}){splitAdapters[0] === adapter.id ? ' · primary' : ''}
              </label>
            {/each}
          </fieldset>
        {/if}
        {#if runtime?.gpuStages.length}
          <ul aria-label="Loaded GPU layers">
            {#each runtime.gpuStages as stage (stage.adapterId)}
              <li>{report?.adapters?.find(({ id }) => id === stage.adapterId)?.name ?? 'GPU'} ({stage.adapterId})
                · Layers {stage.firstLayer + 1}–{stage.firstLayer + stage.layerCount} · {stage.estimatedMib} MiB estimated</li>
            {/each}
          </ul>
        {/if}
        <p class="muted">Estimated memory for {catalog.defaultContext} tokens is {catalog.estimatedRamMib} MiB. Load checks the chosen context and current resource headroom.</p>
        <div class="actions">
          <button type="submit" disabled={commandBusy || chatBusy || (target === 'split' && splitAdapters.length < 2)}>{runtime?.worker === 'stopped' ? 'Reload model' : 'Load model'}</button>
          <button type="button" class="secondary" disabled={commandBusy || !runtime?.context || chatBusy} onclick={() => { void command('unload_local_model'); }}>Unload</button>
        </div>
      </form>
    </section>
    {#if catalog.imported}
      <div class="actions">
        <button class="secondary" disabled={commandBusy || chatBusy} onclick={() => {
          void command('forget_local_model', { id: catalog?.entry.id }, () => selectModel('qwen3-0.6b-q4-k-m'));
        }}>Remove from library</button>
      </div>
    {:else}
    <section aria-label="Downloads">
      <h2>Managed model copy</h2>
      <label class="toggle"><input type="checkbox" checked={runtime?.offline ?? true} onchange={(event) => { void options(runtime?.profile ?? 'balanced', event.currentTarget.checked); }} /> Offline mode</label>
      <label class="toggle"><input type="checkbox" bind:checked={consent} /> Allow this model download from Hugging Face</label>
      <div class="actions">
        <button disabled={commandBusy || !consent || runtime?.offline !== false} onclick={() => {
          void command('download_catalog_model', { consent, modelId: catalog?.entry.id }, (value) => {
            path = String(value);
            consent = false;
            void refreshLibrary().catch((failure) => { error = String(failure); });
          });
        }}>Download</button>
        {#if catalog.managedModel}
          <label class="toggle"><input type="checkbox" bind:checked={removeConsent} /> Remove the managed copy</label>
          <button class="secondary" disabled={commandBusy || !removeConsent || !!runtime?.context} onclick={() => {
            void command('remove_catalog_model', { consent: removeConsent, modelId: catalog?.entry.id }, () => {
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
{/if}

{#if page === 'chat'}
  <h1>Chat Workspace</h1>
  <p class="muted">{runtime?.context ? `${runtime.modelName ?? 'Local model'} · ${runtime.context} token context` : 'Load a local model to start a chat.'}</p>
  {#if !runtime?.context}<button onclick={() => navigate('models')}>Open Model Library</button>{/if}
  <div class="chat-layout">
  <aside class="chat-list" aria-label="Saved chats">
    <button class="new-chat" disabled={chatBusy || chatLoading || attachmentLoading} onclick={createChat}>New chat</button>
    {#each sortedChats as chat (chat.id)}
      <button class={{ secondary: true, selected: activeChat?.id === chat.id }}
        aria-current={activeChat?.id === chat.id ? 'true' : undefined} disabled={chatBusy || chatLoading || attachmentLoading}
        onclick={() => { void selectChat(chat.id); }} title={chat.title}>{chat.title}</button>
    {/each}
    <p class="muted">Saved on this PC</p>
  </aside>
  <div class="chat-detail">
  {#if activeChat}
    <h2>{activeChat.title}</h2>
    {#if rename}
      <form class="actions" onsubmit={renameChat}>
        <label>Chat name <input bind:value={title} required maxlength="80" /></label>
        <button type="submit">Save name</button>
        <button type="button" class="secondary" onclick={() => { rename = false; }}>Cancel</button>
      </form>
    {:else}
      <div class="actions">
        <button class="secondary" disabled={chatBusy} onclick={() => { title = activeChat?.title ?? ''; rename = true; confirmDelete = false; }}>Rename</button>
        <button class="secondary" disabled={chatBusy} onclick={() => { confirmDelete = true; }}>Delete</button>
      </div>
    {/if}
    {#if confirmDelete}
      <p>Delete this chat from this PC?</p>
      <div class="actions">
        <button disabled={chatBusy || chatLoading || attachmentLoading} onclick={() => { void deleteChat(); }}>Delete chat</button>
        <button class="secondary" onclick={() => { confirmDelete = false; }}>Cancel</button>
      </div>
    {/if}
  {/if}
  {#if turns.length || pendingPrompt}
    <section class="conversation" aria-label="Conversation" aria-busy={chatBusy}>
      {#each turns as turn}
        <article class={{ user: turn.role === 'user' }}>
          <strong>{turn.role === 'user' ? 'You' : 'ALIR'}</strong>
          <p>{turn.content}</p>
          {#if turn.role === 'assistant'}
            <button class="secondary" onclick={() => { void exportReply(turn.content); }}>Save reply as…</button>
          {/if}
        </article>
      {/each}
      {#if pendingPrompt}<article class="user"><strong>You</strong><p>{pendingPrompt}</p></article>{/if}
      {#if partial}<article><strong>ALIR</strong><p>{partial}</p></article>{/if}
    </section>
  {/if}
  <form onsubmit={send}>
    <label>Your message <textarea rows="4" maxlength="16000" bind:value={draft} required={!attachments.length} disabled={chatBusy || chatLoading}></textarea></label>
    <label>Attach files <input type="file" multiple onchange={(event) => { void addFiles(event); }}
      disabled={chatBusy || chatLoading || attachmentLoading} /></label>
    <p class="muted">Attach text, Office documents, PDFs, images, or binary file metadata. Excerpts are stored with this chat.</p>
    {#if attachmentLoading}<p role="status">Reading attachments…</p>{/if}
    {#if attachments.length}
      <ul aria-label="Attachments">
        {#each attachments as file (file.id)}
          <li>
            <details><summary>{file.name}{file.kind === 'metadata' ? ' · metadata' : file.kind !== 'text' ? ' · extracted text' : ''}</summary><pre>{file.text}</pre></details>
            <button type="button" class="secondary" disabled={chatBusy || attachmentLoading}
              onclick={() => { attachments = attachments.filter(({ id }) => id !== file.id); }}>Remove attachment</button>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="actions">
      <button type="submit" disabled={chatBusy || chatLoading || attachmentLoading || runtime?.worker !== 'ready' || runtime.safety !== 'normal'}>Send</button>
      <button type="button" class="secondary" disabled={!chatBusy} onclick={() => { void command('stop_generation'); }}>Stop</button>
      <button type="button" class="secondary" disabled={chatBusy || !activeChat || activeChat.contextStart >= turns.length}
        onclick={() => { if (activeChat) saveArchive(updateChat($state.snapshot(archive), activeChat.id, trimContext), activeChat.id); error = ''; }}>Trim oldest from context</button>
    </div>
    <label>Output token limit <input type="number" min="1" max={maxOutput} required bind:value={outputLimit} /></label>
    <p class="muted">The prompt, attachments, and requested output must fit in the loaded context. Choose a larger context in Model Library when memory allows.</p>
  </form>
  {#if activeChat?.contextStart}<p class="muted">{activeChat.contextStart / 2} earlier turns excluded from the model context.</p>{/if}
  {#if storageError}<p role="alert" class="warning">{storageError}</p>{/if}
  {#if replyExport}<p role="status">{replyExport}</p>{/if}
  {#if chatBusy}<p role="status">Generating locally…</p>{/if}
  {#if result}
    <p role="status">{result.promptTokens} prompt tokens · {result.generatedTokens} generated ·
      {result.timeToFirstTokenMs ?? '—'} ms to first token · {result.tokensPerSecond.toFixed(1)} tokens/s{result.finish === 'cancelled' ? ' · Cancelled' : ''}</p>
    {#if result.omittedTurns}<p class="muted">{result.omittedTurns} earlier turns omitted from this request to fit the context.</p>{/if}
  {/if}
  </div>
  </div>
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
  .chat-layout { display: grid; grid-template-columns: minmax(125px, 175px) minmax(0, 1fr); gap: 18px; margin-top: 16px; }
  .chat-list { display: flex; flex-direction: column; align-self: start; gap: 6px; max-height: 65vh; overflow: auto; padding-right: 8px; }
  .chat-list button { text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chat-list button.selected { background: #315885; }
  .chat-list p { margin: 4px 0; font-size: 13px; }
  .chat-detail { min-width: 0; }
  pre { max-height: 180px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; }
  article { background: #162034; border-radius: 8px; padding: 12px; }
  article.user { background: #142846; }
  article p { white-space: pre-wrap; overflow-wrap: anywhere; margin: 5px 0 0; }
  .history { display: grid; grid-template-columns: repeat(auto-fit, minmax(34px, 1fr)); gap: 3px; padding-top: 8px; }
  meter { width: 100%; }
</style>
