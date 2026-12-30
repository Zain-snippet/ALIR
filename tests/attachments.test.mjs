import assert from 'node:assert/strict';
import test from 'node:test';
import { attachmentBytes, decodeText, promptWithAttachments } from '../src/attachments.ts';

test('includes source and OCR text without interpreting their contents', () => {
  const attachments = [
    { id: '1', name: 'math.ts', kind: 'text', text: 'export const two = 2;' },
    { id: '2', name: 'screen.png', kind: 'ocr', text: 'ALIR TEST' },
  ];
  const prompt = promptWithAttachments('Review these.', attachments);
  assert.match(prompt, /\[File "math\.ts"\]\nexport const two = 2;/);
  assert.match(prompt, /\[Image text \(OCR\) "screen\.png"\]\nALIR TEST/);
  assert.equal(attachmentBytes(attachments), 30);
});

test('rejects binary data and accepts UTF-8 and BOM-marked UTF-16', () => {
  assert.equal(decodeText(new TextEncoder().encode('const n = 2;').buffer), 'const n = 2;');
  assert.equal(decodeText(Uint8Array.from([255, 254, 65, 0, 76, 0]).buffer), 'AL');
  assert.throws(() => decodeText(Uint8Array.from([65, 0, 66]).buffer), /no readable plain text/);
});
