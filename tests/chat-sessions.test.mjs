import assert from 'node:assert/strict';
import test from 'node:test';
import { completedTurn, emptyArchive, newChat, removeChat, trimContext, updateChat } from '../src/chatSessions.ts';

test('separate chats restore their own messages and selected chat', () => {
  let archive = newChat(emptyArchive(), 'one', 1);
  archive = updateChat(archive, 'one', (chat) => completedTurn(chat, 'First topic', 'First reply', 2));
  archive = newChat(archive, 'two', 3);
  archive = updateChat(archive, 'two', (chat) => completedTurn(chat, 'Second topic', 'Second reply', 4));
  const loaded = JSON.parse(JSON.stringify(archive));
  assert.equal(loaded.activeId, 'two');
  assert.deepEqual(loaded.chats.map(({ title, messages }) => [title, messages[1].content]),
    [['Second topic', 'Second reply'], ['First topic', 'First reply']]);
});

test('trimming preserves the visible transcript and removing a chat preserves the others', () => {
  let archive = newChat(emptyArchive(), 'one', 1);
  archive = updateChat(archive, 'one', (chat) => trimContext(completedTurn(chat, 'Question', 'Answer', 2)));
  assert.equal(archive.chats[0].messages.length, 2);
  assert.equal(archive.chats[0].contextStart, 2);
  archive = removeChat(newChat(archive, 'two', 3), 'two');
  assert.equal(archive.activeId, 'one');
  assert.equal(archive.chats.length, 1);
});

test('cannot replace an existing chat by reusing its ID', () => {
  const archive = newChat(emptyArchive(), 'one', 1);
  assert.throws(() => newChat(archive, 'one', 2), /already exists/);
  assert.equal(archive.chats.length, 1);
});
