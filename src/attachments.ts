import { invoke } from '@tauri-apps/api/core';

export const MAX_ATTACHMENTS = 6;
export const MAX_ATTACHMENT_BYTES = 16 * 1024;
const MAX_IMAGE_BYTES = 12 * 1024 * 1024;
const MAX_DOCUMENT_BYTES = 24 * 1024 * 1024;
const EXCERPT_BYTES = 10 * 1024;
const encoder = new TextEncoder();

export type Attachment = { id: string; name: string; kind: 'text' | 'ocr' | 'document' | 'metadata'; text: string };

export function fileExcerpt(text: string, limit = EXCERPT_BYTES): string {
  const bytes = encoder.encode(text);
  if (bytes.length <= limit) return text;
  const excerpt = new TextDecoder().decode(bytes.subarray(0, Math.max(0, limit - 32)), { stream: true });
  return `${excerpt}\n[File excerpt shortened]`;
}

export function decodeText(bytes: ArrayBuffer): string {
  if (bytes.byteLength > MAX_ATTACHMENT_BYTES) throw new Error('Text attachments must be 16 KiB or smaller. Choose an excerpt.');
  const data = new Uint8Array(bytes);
  const encoding = data[0] === 255 && data[1] === 254 ? 'utf-16le'
    : data[0] === 254 && data[1] === 255 ? 'utf-16be' : 'utf-8';
  let text: string;
  try { text = new TextDecoder(encoding, { fatal: true }).decode(data); }
  catch { throw new Error('Choose a UTF-8 text file or a PNG, JPEG, or WebP image.'); }
  if (!text.trim() || /[\x00-\x08\x0B\x0C\x0E-\x1F]/.test(text)) {
    throw new Error('This file has no readable plain text.');
  }
  return text;
}

export function attachmentBytes(attachments: Attachment[]): number {
  return attachments.reduce((size, file) => size + encoder.encode(file.text).length, 0);
}

export function promptWithAttachments(prompt: string, attachments: Attachment[]): string {
  if (attachments.length === 0) return prompt;
  return [prompt, ...attachments.map((file) => {
    const name = file.name.replace(/[\r\n]+/g, ' ');
    const type = file.kind === 'ocr' ? 'Image text (OCR)' : file.kind === 'metadata' ? 'File metadata' : 'File';
    return `[${type} ${JSON.stringify(name)}]\n${file.text}\n[End attachment]`;
  })].join('\n\n');
}

export async function readAttachment(file: File): Promise<Attachment> {
  const name = file.name.slice(0, 250);
  const id = crypto.randomUUID();
  if (!/^image\/(png|jpeg|webp|bmp|gif)$/i.test(file.type) && !/\.(png|jpe?g|webp|bmp|gif)$/i.test(file.name)) {
    const sample = await file.slice(0, EXCERPT_BYTES).arrayBuffer();
    const bytes = new Uint8Array(sample);
    const signature = String.fromCharCode(...bytes.slice(0, 5));
    if (file.size <= MAX_DOCUMENT_BYTES && (signature.startsWith('%PDF-') || signature.startsWith('PK\x03\x04'))) {
      const result = await invoke<{ kind: string; text: string }>('read_document', await file.arrayBuffer());
      return { id, name, kind: 'document', text: fileExcerpt(result.text) };
    }
    try {
      const text = decodeText(sample);
      return { id, name, kind: 'text', text: sample.byteLength < file.size ? `${text}\n[File excerpt]` : text };
    } catch {
      const header = [...bytes.slice(0, 32)].map((byte) => byte.toString(16).padStart(2, '0')).join(' ');
      return { id, name, kind: 'metadata', text: `${file.size} bytes\nFirst bytes: ${header || '(empty)'}\nNo text was extracted.` };
    }
  }
  if (file.size > MAX_IMAGE_BYTES) throw new Error('Images must be 12 MiB or smaller.');
  const image = await createImageBitmap(file);
  try {
    const canvas = document.createElement('canvas');
    const scale = Math.min(1, 2048 / Math.max(image.width, image.height));
    canvas.width = Math.max(1, Math.floor(image.width * scale));
    canvas.height = Math.max(1, Math.floor(image.height * scale));
    const context = canvas.getContext('2d', { alpha: false });
    if (!context) throw new Error('The image could not be prepared for local OCR.');
    context.fillStyle = '#fff';
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(image, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.9));
    if (!blob) throw new Error('The image could not be encoded for local OCR.');
    const text = await invoke<string>('read_image_text', await blob.arrayBuffer());
    return { id, name, kind: 'ocr', text: fileExcerpt(text) };
  } finally {
    image.close();
  }
}
