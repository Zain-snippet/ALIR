import { invoke } from '@tauri-apps/api/core';

type Confidence = 'Valid' | 'Stale' | 'Unavailable';

export interface Reading<Value> {
  confidence: Confidence;
  value: Value | null;
  timestampMs: number | null;
}

export interface TelemetrySample {
  timestampMs: number;
  cpuPercent: Reading<number>;
  memory: Reading<{ totalBytes: number; availableBytes: number }>;
  cpuTemperatureC: Reading<number>;
}

export interface Adapter {
  id: string;
  name: string;
  vendorId: number;
  deviceId: number;
  dedicatedBytes: number;
  sharedBytes: number;
  software: boolean;
  temperatureC: Reading<number>;
}

export interface HardwareReport {
  timestampMs: number;
  os: string;
  architecture: string;
  cpu: string;
  logicalProcessors: number | null;
  instructionSets: string[];
  storageAvailableBytes: number | null;
  adapters: Adapter[] | null;
  adapterError: string | null;
  telemetry: TelemetrySample;
}

export function scanHardware(): Promise<HardwareReport> {
  return invoke('hardware_report');
}

export function readTelemetry(): Promise<TelemetrySample[]> {
  return invoke('telemetry_history');
}

export function gib(bytes: number | null | undefined): string {
  return bytes == null ? 'Unavailable' : `${(bytes / 1024 ** 3).toFixed(1)} GiB`;
}

export function temperature(reading: Reading<number> | undefined): string {
  return reading?.confidence === 'Valid' && reading.value != null
    ? `${reading.value.toFixed(1)} °C`
    : (reading?.confidence ?? 'Unavailable');
}
