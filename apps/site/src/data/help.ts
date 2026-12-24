export interface HelpItem {
  symptom: string;
  fix: string;
  link?: { href: string; text: string };
}

export interface HelpGroup {
  title: string;
  items: HelpItem[];
}

// Symptoms are in the words people use. Each fix comes from the docs or the app's own messages.
export const helpGroups: HelpGroup[] = [
  {
    title: 'Installing on Android',
    items: [
      { symptom: 'My browser says the file may be harmful', fix: 'Every app that does not come from a store gets this message. Tap Keep.' },
      { symptom: 'Play Protect says App scan recommended', fix: 'Tap Scan app, wait a few seconds for This app looks safe, then tap Install. It shows because HQ is not on the Play Store yet. The file is signed. More details also offers Install without scanning, which asks for your PIN or fingerprint.', link: { href: '/guides/install-android/', text: 'The install guide' } },
      { symptom: 'The app says HQ has stopped and Start HQ does not help', fix: 'Your Vault is safe. On that screen tap Save a copy of my Vault first, then Copy details. Do not uninstall the app or clear its data: either one deletes your Vault from the phone.', link: { href: '/docs/hq-wont-start/', text: 'When HQ will not start' } },
      { symptom: 'HQ stops answering when my phone sleeps', fix: 'Android can pause apps that run in the background. Leave the phone on a charger if you want HQ to reply while you sleep, and follow the app\'s Keep running screen, which lists what to change.', link: { href: '/docs/hq-mobile/', text: 'The phone guide' } },
    ],
  },
  {
    title: 'The AI service',
    items: [
      { symptom: 'It says auth error (401)', fix: 'The service refused the key. Look for a stray space or character, an expired key, or a key from a different service.', link: { href: '/guides/ai-key/', text: 'Get an AI key' } },
      { symptom: "HQ says the AI service isn't answering", fix: 'HQ itself is fine, and your Vault and tasks still work. Check the key under Settings, AI service and keys, and that the account still has credit.' },
      { symptom: 'It says rate limited or overloaded', fix: 'The service is busy or the key hit its cap. Try again later or raise the cap.' },
      { symptom: 'Chat says no provider is available', fix: 'The server runs an older release. Update with hq update --apply, or use an OpenRouter key.', link: { href: '/docs/first-run/', text: 'First run' } },
    ],
  },
  {
    title: 'Using HQ',
    items: [
      { symptom: 'I cannot find my list of chats, or New chat', fix: 'There is one main chat, on every device and in Telegram and Discord, and each topic can have a chat of its own under Topics. Search finds anything said before, and earlier chats open from search results.', link: { href: '/docs/topics/', text: 'One chat and topics' } },
      { symptom: 'My messages disappeared behind cards', fix: 'HQ filed messages you had already read into topics while you were away. Tap a card to read them, or use Undo on the line that says what was tidied. Nothing was deleted. Switch it off with Tidy while I\'m away.', link: { href: '/docs/topics/', text: 'One chat and topics' } },
      { symptom: 'HQ changed a note and I want it back', fix: 'Press Undo on the reply that says HQ changed notes. A note HQ made goes to the Trash, where Restore brings it back.', link: { href: '/docs/undo-and-stop/', text: 'Undo and Stop everything' } },
      { symptom: 'My phone does not have something I read about here', fix: 'It may be in the test versions only. Open Settings, then Updates, and turn on Get test versions. Test versions may have problems, and you can go back only when a regular version is newer.', link: { href: '/new/', text: 'What is new' } },
      { symptom: 'I cannot find HQ Home or HQ Keys', fix: 'Both are separate apps that install from inside HQ. Open Settings, then Updates.', link: { href: '/docs/hq-mobile/', text: 'The phone guide' } },
      { symptom: 'I want HQ to stop everything it is allowed to do', fix: 'Open Helpers and press the red stop sign, Stop everything. It takes back every permission on your computers, declines every waiting request and stops every helper.', link: { href: '/docs/undo-and-stop/', text: 'Undo and Stop everything' } },
    ],
  },
  {
    title: 'Computers and servers',
    items: [
      { symptom: 'Terminal says command not found: brew', fix: 'Install Homebrew first from brew.sh, then run the minisign line again.' },
      { symptom: 'Windows will not run HQ Lite', fix: 'Windows may refuse a program that is not code-signed yet. The installer tells you and stops, and nothing is broken. Full HQ in WSL2 is the other edition.', link: { href: '/docs/corporate-workstation/', text: 'HQ on a work computer' } },
      { symptom: 'The web page loads but every panel says 401', fix: 'The browser did not keep the sign-in token. Open the sign-in link again in a fresh tab.', link: { href: '/docs/hetzner/', text: 'Deploying on Hetzner' } },
      { symptom: 'I do not know what is wrong', fix: 'Run hq doctor. It checks your setup and says what is wrong in plain words.' },
    ],
  },
];
