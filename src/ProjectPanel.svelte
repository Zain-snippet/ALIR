<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { fileExcerpt, type Attachment } from './attachments';
  import { generate, getRuntime } from './inference';

  type Root = { id: string; path: string };
  type FileEntry = { name: string; folder: boolean; bytes: number };
  type Listing = { entries: FileEntry[]; limited: boolean };
  type Snapshot = { path: string; bytes: number; kind: string; text: string; revision: string | null };

  let { visible, onAttach }: { visible: boolean; onAttach: (file: Attachment) => void } = $props();
  let root = $state<Root>();
  let folder = $state('');
  let listing = $state<Listing>();
  let selected = $state<Snapshot>();
  let newFile = $state(false);
  let filename = $state('');
  let text = $state('');
  let task = $state('');
  let proposal = $state('');
  let draftSource = $state<{ text: string; start: number; end: number; selected: boolean }>();
  let fetching = $state(false);
  let drafting = $state(false);
  let notice = $state('');
  let error = $state('');
  let outputTokens = $state(256);
  let editor = $state<HTMLTextAreaElement>();
  let canEdit = $derived(newFile || !!selected?.revision);
  let dirty = $derived(canEdit && (text !== (selected?.text ?? '') || (newFile && !!filename)));
  let sourcePath = $derived(newFile ? filename.trim() : selected?.path ?? '');

  function clearEditor() {
    selected = undefined;
    newFile = false;
    filename = '';
    text = '';
    task = '';
    proposal = '';
    draftSource = undefined;
  }

  async function openProject() {
    fetching = true;
    error = '';
    try {
      const opened = await invoke<Root | null>('open_project');
      if (!opened) return;
      root = opened;
      folder = '';
      listing = undefined;
      clearEditor();
      listing = await invoke<Listing>('list_project_files', { id: opened.id, folder });
      notice = '';
    } catch (failure) { error = String(failure); }
    finally { fetching = false; }
  }

  async function browse(path: string) {
    if (!root) return;
    fetching = true;
    error = '';
    try {
      listing = await invoke<Listing>('list_project_files', { id: root.id, folder: path });
      folder = path;
    } catch (failure) { error = String(failure); }
    finally { fetching = false; }
  }

  async function openFile(path: string) {
    if (!root) return;
    fetching = true;
    error = '';
    try {
      const snapshot = await invoke<Snapshot>('read_project_file', { id: root.id, path });
      clearEditor();
      selected = snapshot;
      text = snapshot.text;
      notice = '';
    } catch (failure) { error = String(failure); }
    finally { fetching = false; }
  }

  function startFile() {
    clearEditor();
    newFile = true;
    filename = folder && `${folder}/`;
    notice = '';
    error = '';
  }

  function excerpt() {
    const start = editor?.selectionStart ?? 0;
    const end = editor?.selectionEnd ?? 0;
    return start !== end ? text.slice(start, end) : text;
  }

  function attachFile() {
    if (!sourcePath || !text) return;
    onAttach({
      id: crypto.randomUUID(),
      name: sourcePath,
      kind: selected?.kind === 'Binary metadata' ? 'metadata' : 'text',
      text: fileExcerpt(excerpt()),
    });
  }

  async function draftFile() {
    if (!task.trim() || !canEdit) return;
    error = '';
    notice = '';
    drafting = true;
    proposal = '';
    draftSource = undefined;
    try {
      const runtime = await getRuntime();
      if (!runtime.context || runtime.worker !== 'ready') throw new Error('Load a model in Model Library first.');
      const output = Math.min(outputTokens, Math.floor(runtime.context / 2));
      const limit = Math.max(64, Math.min(8000, (runtime.context - output - 120) * 2));
      const start = editor?.selectionStart ?? 0;
      const end = editor?.selectionEnd ?? 0;
      const selected = start !== end;
      const input = selected ? text.slice(start, end) : text;
      if (new TextEncoder().encode(input).length > limit) {
        throw new Error('Select a smaller passage in the editor or load the model with a larger context.');
      }
      draftSource = { text, start: selected ? start : 0, end: selected ? end : text.length, selected };
      const source = input ? `\n\nCurrent ${selected ? 'selection' : 'file'}:\n${input}` : '';
      const instruction = `Write the plain text ${selected ? 'replacement for the selected passage of' : 'contents of'} ${JSON.stringify(sourcePath || 'a new file')}. Return only the requested text.\n\nRequest: ${task.trim()}${source}`;
      const stats = await generate([{ role: 'user', content: instruction }], output, (chunk) => { proposal += chunk; });
      const fenced = proposal.match(/^\s*```[^\r\n]*\r?\n([\s\S]*?)\r?\n```\s*$/);
      if (fenced) proposal = fenced[1];
      if (stats.finish === 'limit') notice = 'The draft reached its token limit. Review it for completeness.';
      if (stats.finish === 'cancelled') notice = 'Generation stopped. The draft may be incomplete.';
      if (!proposal.trim()) notice ||= 'The model returned no file contents.';
    } catch (failure) { error = String(failure); }
    finally { drafting = false; }
  }

  function applyDraft() {
    if (!draftSource || draftSource.text !== text) {
      error = 'The editor changed. Draft again to use the new contents.';
      return;
    }
    text = text.slice(0, draftSource.start) + proposal + text.slice(draftSource.end);
    proposal = '';
    draftSource = undefined;
  }

  async function save() {
    if (!root || !sourcePath || !canEdit) return;
    const id = root.id;
    const path = sourcePath;
    fetching = true;
    error = '';
    notice = '';
    try {
      await invoke('save_project_file', { id, path, text, revision: selected?.revision ?? null });
      notice = `Saved ${path}`;
      selected = await invoke<Snapshot>('read_project_file', { id, path });
      newFile = false;
      text = selected.text;
      proposal = '';
      listing = await invoke<Listing>('list_project_files', { id, folder });
    } catch (failure) { error = String(failure); }
    finally { fetching = false; }
  }

  async function exportText() {
    fetching = true;
    error = '';
    try {
      const basename = sourcePath.split(/[\\/]/).pop() || 'alir-output.txt';
      const name = selected && !selected.revision ? `${basename}.txt` : basename;
      const result = await invoke<string | null>('save_text_as', { name, text });
      if (result) notice = `Saved to ${result}`;
    } catch (failure) { error = String(failure); }
    finally { fetching = false; }
  }

  async function stop() {
    try { await invoke('stop_generation'); }
    catch (failure) { error = String(failure); }
  }
</script>

{#if visible}
  <h1>Projects</h1>
  <div class="actions">
    <button onclick={openProject} disabled={fetching || drafting || dirty}>Open folder</button>
    {#if root}<span class="location">{root.path}</span>{/if}
  </div>
  {#if !root}<p>Choose a local folder to browse files, send excerpts to a chat, and save reviewed edits.</p>{/if}
  {#if root}
    <div class="project-layout">
      <section class="files" aria-label="Project files">
        <h2>Files</h2>
        <div class="actions">
          {#if folder}
            <button class="secondary" disabled={fetching || drafting} onclick={() => { void browse(folder.split('/').slice(0, -1).join('/')); }}>Up</button>
          {/if}
          <button class="secondary" disabled={fetching || drafting} onclick={() => { void browse(folder); }}>Refresh</button>
          <button class="secondary" disabled={fetching || drafting || dirty} onclick={startFile}>New file</button>
        </div>
        <p class="location">{folder || 'Project root'}</p>
        {#if listing}
          {#if listing.limited}<p>Showing up to 500 directory entries.</p>{/if}
          {#if !listing.entries.length}<p>No files in this folder.</p>{/if}
          <ul>
            {#each listing.entries as entry (entry.name)}
              {const path = $derived(folder ? `${folder}/${entry.name}` : entry.name)}
              <li><button class={{ secondary: true, current: selected?.path === path }} title={path}
                disabled={fetching || drafting || (!entry.folder && dirty)}
                onclick={() => { void (entry.folder ? browse(path) : openFile(path)); }}>
                {entry.name}{entry.folder ? '/' : ''}
              </button></li>
            {/each}
          </ul>
        {/if}
      </section>
      <section aria-label="File workspace">
        {#if newFile}
          <label>New file path <input bind:value={filename} placeholder="notes.md or report.docx" disabled={fetching || drafting} /></label>
        {:else if selected}
          <h2 class="location">{selected.path}</h2>
          <p>{selected.kind} · {selected.bytes.toLocaleString()} bytes</p>
        {:else}
          <h2>File workspace</h2>
          <p>Open a file or create a new one.</p>
        {/if}
        {#if selected || newFile}
          <label>{canEdit ? 'File contents' : 'Extracted content'}
            <textarea rows="12" bind:this={editor} bind:value={text} readonly={!canEdit} disabled={fetching || drafting} spellcheck="false"></textarea>
          </label>
          <div class="actions">
            {#if canEdit}<button disabled={!dirty || !sourcePath || fetching || drafting} onclick={save}>Save {newFile ? 'new file' : 'edits'}</button>{/if}
            {#if dirty}<button class="secondary" disabled={fetching || drafting}
              onclick={() => { if (newFile) clearEditor(); else text = selected?.text ?? ''; }}>Discard draft edits</button>{/if}
            <button class="secondary" disabled={!text || fetching || drafting} onclick={exportText}>Save as…</button>
            <button class="secondary" disabled={!text || !sourcePath || fetching || drafting} onclick={attachFile}>Attach excerpt to chat</button>
          </div>
          {#if canEdit}
            <form onsubmit={(event) => { event.preventDefault(); void draftFile(); }}>
              <label>Instructions for the model <textarea rows="2" maxlength="4000" bind:value={task} disabled={drafting}></textarea></label>
              <div class="actions">
                <button type="submit" disabled={fetching || drafting || !task.trim()}>Draft file with model</button>
                {#if drafting}<button type="button" class="secondary" onclick={stop}>Stop</button>{/if}
                <label>Draft token limit <input type="number" min="32" max="2048" required bind:value={outputTokens} /></label>
              </div>
            </form>
          {/if}
          {#if proposal || drafting}
            <h3>Model draft</h3>
            {#if drafting}<p role="status">Drafting locally…</p>{/if}
            <pre>{proposal}</pre>
            <button disabled={drafting || !proposal.trim()} onclick={applyDraft}>
              {draftSource?.selected ? 'Replace selection with draft' : 'Use draft in editor'}
            </button>
          {/if}
        {/if}
      </section>
    </div>
  {/if}
  {#if fetching}<p role="status">Working with local files…</p>{/if}
  {#if notice}<p role="status">{notice}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
{/if}

<style>
  h1 { margin: 0 0 16px; font-size: 28px; }
  h2 { margin-top: 0; font-size: 18px; }
  p, .location { color: #a9b8cf; overflow-wrap: anywhere; }
  .project-layout { display: grid; grid-template-columns: minmax(0, 210px) minmax(0, 1fr); gap: 16px; margin-top: 16px; }
  section { min-width: 0; background: #101827; border: 1px solid #27364a; border-radius: 12px; padding: 16px; }
  .files ul { list-style: none; padding: 0; max-height: 52vh; overflow: auto; }
  .files li { margin-block: 4px; }
  .files li button { text-align: left; width: 100%; overflow-wrap: anywhere; }
  .files li button.current { background: #2f5380; }
  .actions { display: flex; gap: 7px; flex-wrap: wrap; align-items: center; margin: 8px 0; }
  button { border: 0; border-radius: 6px; padding: 8px 11px; font: inherit; color: #fff; background: #2563eb; cursor: pointer; white-space: normal; }
  button:disabled { opacity: 0.5; cursor: default; }
  .secondary { background: #26364f; }
  label { display: grid; gap: 6px; margin: 8px 0; }
  textarea, input { width: 100%; color: #e2e8f0; background: #090d16; border: 1px solid #35445f; border-radius: 6px; padding: 8px; }
  textarea, pre { font: 13px/1.45 Consolas, monospace; }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 35vh; overflow: auto; }
  .error { color: #fca5a5; }
  @media (max-width: 900px) { .project-layout { grid-template-columns: minmax(0, 1fr); } }
</style>
