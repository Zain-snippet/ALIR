import { Channel, invoke } from '@tauri-apps/api/core';

export type Profile = 'eco' | 'balanced' | 'performance';
export type Status = 'idle' | 'loading' | 'ready' | 'generating' | 'stopped';
export type Safety = 'normal' | 'throttled' | 'stopped' | 'recovering';
export type Message = { role: 'user' | 'assistant'; content: string };
export type Stats = {
  finish: 'end_of_turn' | 'limit' | 'cancelled';
  promptTokens: number;
  omittedTurns: number;
  generatedTokens: number;
  timeToFirstTokenMs: number | null;
  elapsedMs: number;
  tokensPerSecond: number;
  peakWorkerCommitMib: number | null;
};
export type Runtime = {
  worker: Status;
  safety: Safety;
  profile: Profile;
  effectiveProfile: Profile;
  device: 'cpu' | { cuda: { adapter_id: string } } | { cuda_split: unknown } | null;
  modelName: string | null;
  gpuStages: { adapterId: string; firstLayer: number; layerCount: number; estimatedMib: number }[];
  context: number | null;
  memoryLimitMib: number | null;
  loadMs: number | null;
  benchmark: Stats | null;
  actionLog: { timestampMs: number; safety: Safety; reason: string }[];
  offline: boolean;
};
export type Library = {
  entry: { id: string; name: string; architecture: string; quantization: string; modelBytes: number; sha256: string; splitSupported: boolean };
  choices: { id: string; name: string }[];
  catalogVersion: number;
  localPath: string;
  managedModel: boolean;
  weightFormat: 'gguf' | 'safetensors';
  defaultContext: number;
  maxContext: number;
  estimatedRamMib: number;
  cudaBuilt: boolean;
  imported: boolean;
  importsError: string | null;
};

export function getRuntime(): Promise<Runtime> {
  return invoke('runtime_status');
}

export function getLibrary(modelId?: string): Promise<Library> {
  return invoke('model_library', { modelId: modelId ?? null });
}

export async function generate(messages: Message[], maxTokens: number, receive: (chunk: string) => void): Promise<Stats> {
  const encoder = new TextEncoder();
  let start = 0;
  let bytes = 0;
  for (let index = messages.length - 1; index >= 0; index -= index === messages.length - 1 ? 1 : 2) {
    const first = index === messages.length - 1 ? index : index - 1;
    bytes += encoder.encode(JSON.stringify(messages.slice(first, index + 1))).length;
    if (bytes > 30 * 1024) {
      if (index === messages.length - 1) throw new Error('The current message and attachments are too large. Shorten them before sending.');
      break;
    }
    start = first;
  }
  const stats = await invoke<Stats>('generate_chat', {
    request: { messages: messages.slice(start), maxTokens, greedy: false, compact: true },
    output: new Channel<string>(receive),
  });
  return { ...stats, omittedTurns: stats.omittedTurns + start / 2 };
}
