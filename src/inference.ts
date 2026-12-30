import { Channel, invoke } from '@tauri-apps/api/core';

export type Profile = 'eco' | 'balanced' | 'performance';
export type Status = 'idle' | 'loading' | 'ready' | 'generating' | 'stopped';
export type Safety = 'normal' | 'throttled' | 'stopped' | 'recovering';
export type Message = { role: 'user' | 'assistant'; content: string };
export type Stats = {
  finish: 'end_of_turn' | 'limit' | 'cancelled';
  promptTokens: number;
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
  device: 'cpu' | { cuda: { adapter_id: string } } | null;
  context: number | null;
  memoryLimitMib: number | null;
  loadMs: number | null;
  benchmark: Stats | null;
  actionLog: { timestampMs: number; safety: Safety; reason: string }[];
  offline: boolean;
};
export type Library = {
  entry: { name: string; architecture: string; quantization: string; modelBytes: number; sha256: string };
  catalogVersion: number;
  localPath: string;
  managedModel: boolean;
  defaultContext: number;
  estimatedRamMib: number;
  cudaBuilt: boolean;
};

export function getRuntime(): Promise<Runtime> {
  return invoke('runtime_status');
}

export function getLibrary(): Promise<Library> {
  return invoke('model_library');
}

export function generate(messages: Message[], maxTokens: number, receive: (chunk: string) => void): Promise<Stats> {
  return invoke('generate_chat', {
    request: { messages, maxTokens, greedy: false },
    output: new Channel<string>(receive),
  });
}
