import type { Message } from './inference';

export const MAX_CHATS = 100;
export const MAX_TURNS = 500;

export type Chat = { id: string; title: string; messages: Message[]; contextStart: number; updatedAt: number };
export type ChatArchive = { version: 1; activeId: string | null; chats: Chat[] };

export function emptyArchive(): ChatArchive {
  return { version: 1, activeId: null, chats: [] };
}

export function newChat(archive: ChatArchive, id: string, now: number): ChatArchive {
  if (archive.chats.length >= MAX_CHATS) throw new Error('Delete a chat before creating another. The local limit is 100 chats.');
  if (archive.chats.some((chat) => chat.id === id)) throw new Error('This chat already exists.');
  const chat: Chat = { id, title: 'New chat', messages: [], contextStart: 0, updatedAt: now };
  return { ...archive, activeId: id, chats: [chat, ...archive.chats] };
}

export function updateChat(archive: ChatArchive, id: string, update: (chat: Chat) => Chat): ChatArchive {
  return { ...archive, chats: archive.chats.map((chat) => chat.id === id ? update(chat) : chat) };
}

export function removeChat(archive: ChatArchive, id: string): ChatArchive {
  const chats = archive.chats.filter((chat) => chat.id !== id);
  return { ...archive, chats, activeId: archive.activeId === id ? (chats[0]?.id ?? null) : archive.activeId };
}

export function completedTurn(chat: Chat, user: string, assistant: string, now: number): Chat {
  if (chat.messages.length >= MAX_TURNS * 2) throw new Error('This chat has reached 500 turns. Start another chat to continue.');
  const title = chat.messages.length === 0 && chat.title === 'New chat'
    ? user.replace(/\s+/g, ' ').trim().slice(0, 60)
    : chat.title;
  return { ...chat, title, updatedAt: now, messages: [...chat.messages,
    { role: 'user', content: user }, { role: 'assistant', content: assistant }] };
}

export function trimContext(chat: Chat): Chat {
  return { ...chat, contextStart: Math.min(chat.contextStart + 2, chat.messages.length) };
}
