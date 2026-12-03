export interface NewItem {
  title: string;
  body: string;
}

// Written by hand from CHANGELOG.md for people, not developers. The full changelog stays on GitHub.
export const CHECKED_ON = '2026-12-03';

export const whatsNew: NewItem[] = [
  { title: 'One long chat, with no list of chats', body: 'The phone and the web show one main chat, and Telegram and Discord messages from you land in it too. The chat switcher, New chat and All chats are gone. Search finds anything said before, and the Shelf on the web keeps files and links. Earlier chats are kept as they were.' },
  { title: 'Choose which AI HQ uses', body: 'Settings, then AI service, has a picker for the model. The GitHub Copilot models your account can use right now are listed, with the other services you have set up. Your pick is used for every chat and task, and the chat shows the same model.' },
  { title: 'A PIN for the app, and Private chats stay behind it', body: 'Set a 4 to 8 digit PIN under Settings, Safety. HQ asks for it when the app opens and after five minutes away, and refuses Private chats while it is locked.' },
  { title: 'HQ no longer stays stopped over a damaged settings file', body: 'HQ keeps the last settings file that worked and restores it at start if the current one cannot be read. If the app still says HQ has stopped, the page When HQ will not start says what to save first and what not to do.' },
  { title: 'Summaries of your saved notes are off until you ask', body: 'HQ used to send up to 30 saved notes at a time to a model every couple of hours to write summaries. That now happens only if you turn on Summarise notes with a model under Settings, What HQ remembers. Saving a memory from a chat is done on the device, from your own sentences.' },
  { title: 'Reminders ring on the phone, even in Standby', body: 'A reminder shows as a card with Done and two snoozes, and its notification has the same buttons. The phone is woken at the reminder\'s time.' },
  { title: 'Send the next message while HQ is still replying', body: 'The message waits as the next one and goes out when the reply ends. While HQ works the phone shows one live line for what it is doing now, and suggestion pills come after the reply.' },
  { title: 'Model access from someone you trust, in person', body: 'Someone with a model key can hand your HQ access with a one-time QR code and six digits, so you need no card of your own. The key is tested and stored on your side.' },
  { title: 'The app has four places: Vault, Chat, Inbox and Settings', body: 'The web and desktop app were rebuilt around the same four places as the phone. The Vault has a folder tree, Back and Forward, and a Move button for notes and folders.' },
  { title: 'Connect a computer with one line', body: 'With no computer paired, the phone\'s Start a helper sheet shows the exact line to paste, with a Copy button, and a Scan the code button for the pairing.' },
  { title: 'Answer a helper\'s question from the notification', body: 'When a coding helper waits for your OK, the notification says what it asks and has buttons such as Allow once, so you do not have to open the app first.' },
  { title: 'Long chats fold instead of forgetting', body: 'Older messages are summarised into blocks you can search and restore, instead of being dropped after about 20 messages.' },
  { title: 'Code from your phone with your own GitHub', body: 'HQ Coder does real work on GitHub from a phone. You make your own private GitHub App, so nothing is shared with anyone else.' },
  { title: 'Make a big document smaller', body: 'HQ Suite can turn a large document into a note: text and tables kept, pictures stored once and recompressed, with a report of what was saved and left out.' },
  { title: 'Suggestions under a reply', body: 'HQ may offer one next step under an answer, such as turning a pasted list into tasks, with Yes, Not now and Schedule. Those suggestions are chosen on your device.' },
  { title: 'A chat keeps your place', body: 'A finished reply no longer jumps the chat, and older messages added above stay put.' },
];
