# Changelog

What changed in each release of AdCtrl for Linux, newest first. Every release on the [Releases page](https://github.com/VoidedKN0X/AdCtrl-Linux/releases) has the same notes, with the download and its SHA-256.

This file follows the release list in the app's AppStream metadata (`data/com.vknxworks.AdCtrl.metainfo.xml`), which is what GNOME Software shows.

## v1.0.36 (2027-01-02)

**Fixed**

- With the phone on its side and the keyboard open there is only a low strip left for the app. The field you type in now stays in sight there in more cases, also with very large text
- Pause schedule of the blocked services: a number that can't be is now marked, and the app says what it can be. Before, the old number was kept without a word. An hour like 99 can no longer be saved
- A page can be scrolled with a finger that starts on a text that can be marked, such as a rule
- A tap on the hour or the minute of a pause opens the on-screen keyboard
- When an ntfy server sends the app on to another server, that one is no longer told the address the app came from
- A newer library for the connection with the phone's keyring, where the app keeps its keys

Tested on a PC with the phone's system and made-up servers: right and wrong times in the pause schedule, a fixed address added, how long queries are kept, the rewrites; 400 starts with and without a PIN. On a Fairphone 6: the update from 1.0.35 with a PIN, the sign-in kept, a wrong and the right PIN, five starts while locked. Not tried: a real AdGuard Home or Pi-hole.

## v1.0.35 (2027-01-01)

**Fixed:** **A time typed wrong is no longer saved as another one.** In the times of a pause (protection, blocked services) letters, an emptied field, 24 hours or 60 minutes could become a time you hadn't typed. Now the time from before stays.

- A file read at the very moment it is saved for the first time no longer counts as damaged.

Tested on a PC with the phone's system and a made-up AdGuard Home server: letters, an emptied field, 24, 60 and 7 typed, 00:00 as the end of the day, two equal times refused, with what the server got read back; all pages in German with large text; a missing and a damaged lock file. On a Fairphone 6: the update from 1.0.34 with a PIN, a wrong and the right PIN, and locking again. Not tried: a real AdGuard Home server.

## v1.0.34 (2026-12-31)

**Fixed:** **Wrong entries are marked in red and not saved as something else**: numbers in the DNS server, DHCP, query log and statistics settings, and addresses. A domain like 1.2.3.400 or a client ID like 300.1.1.1 was taken as a name; now it's seen as a mistyped IP address.

After a window to save a file, the app could now and then close by itself; that is fixed. With the phone on its side and back upright, a large number no longer keeps the window too wide. The settings page shows imported settings at once. The question before copying settings to another server now says "1 change is made" for a single change.

Tested on a PC with the phone's system and a made-up AdGuard Home server that keeps what it gets: the DNS server page, statistics and log times, DNS rewrites, filter lists, own rules, clients, blocked services, pause times, a second server and copying settings to it, each changed, saved and compared with what the server received; wrong and right entries in the fields; 400 starts with and without a PIN. On a Fairphone 6: the update from 1.0.33 with a PIN, a wrong and the right PIN. Not tried: a real AdGuard Home server with this version, and the phone's own password prompt and fingerprint reader.

## v1.0.33 (2026-12-31)

**Corrected: the privacy text in the settings.** It said that AdCtrl only talks to your own AdGuard Home servers. It now also says that, with push through ntfy on, it connects to the ntfy server you chose. What the app connects to hasn't changed.

Checked on a PC with the phone's system and made-up data: the settings page in English, Dutch, German and French on a screen of 360 points, also at 1.3 and 2 times the text size. On a Fairphone 6: updated from the last version with an app PIN, a wrong and the right PIN, five starts, the settings page. Not tried: a real finger on the screen.

## v1.0.32 (2026-12-30)

**"Forgot PIN?"** now asks this phone's keyring first. When the keyring had been locked while the PIN page was up and its question was closed or not answered, the servers with their passwords, the statistics and AdCtrl's settings were deleted, and only then it turned out that the lock couldn't go. Now nothing is deleted until the keyring is open. (Found in tests on a PC with the phone's system.)

Tested on a PC with the phone's system and made-up data: "Forgot PIN?" refused at the phone's question, and with the keyring locked after the PIN page came: its question closed, not answered for two minutes, answered after 25 seconds, and a PIN typed meanwhile, with the app's files compared before and after; the PIN page; the pages in a window 360 px wide, in normal and larger text, in German and French; the first pages left alone for 30 seconds. On a Fairphone 6: the update from 1.0.31 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: the phone's own password prompt and fingerprint reader.

## v1.0.31 (2026-12-30)

**"Retry" after the keyring's password prompt was closed:** it didn't bring the prompt back, so AdCtrl showed nothing of your server until it was started again. "Retry" now asks for the password again, and the page loads by itself as soon as it's given. (Seen on a PC with the phone's system.)

**Very large text:** the hints in empty fields get smaller letters instead of being cut off, and long words in the German texts break where they should.

**Screen readers:** fields that only show a hint are read out with their name.

**German dates** are written with their dot ("29. Dez. 2026").

Tested on a PC with the phone's system and a made-up AdGuard Home server: 34 pages and small windows, light and dark, in normal and in very large text, in English, German and French, upright and on its side; the keyring shut, refused, and opened after 3, 15 and 25 seconds, with and without a PIN, and with the newer keyring service oo7, new and moved over; the PIN page with a keyboard and by touch, "Forgot PIN?" refused and agreed to; 400 starts, half of them locked. On a Fairphone 6, also with the made-up server: the update from 1.0.30 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real AdGuard Home server, the phone's own password prompt and fingerprint reader.

## v1.0.30 (2026-12-30)

**Fixed: a keyring that answers late.** If your phone's keyring still waits for its password when you type your PIN, the lock page now says "Waiting for the keyring" and AdCtrl opens by itself as soon as the password is given. Before, it gave up and you had to type the PIN again.

**A server without a password** (added by importing your settings) now says that no password is saved on this phone and has a button "Enter the password". AdCtrl no longer sends an empty password to it.

**Very large text:** the names of the tabs, page titles such as "Copy settings to another server", headings, the lines of the query log and the marks on the You page are whole instead of ending in "…".

Tested on a Fairphone 6: updating over 1.0.29 with an app PIN, a wrong and a right PIN, five starts from the lock page, and large text. The rest was seen in the same system on a PC, with a made-up AdGuard Home server; the start was repeated 200 times there. Turning the phone itself and a finger on the screen were not tried.

## v1.0.29 (2026-12-30)

With the phone on its side, the page for your PIN goes back to its top after a wrong PIN, so you see "Wrong PIN" or how long to wait. Before, that text stayed out of sight when you had scrolled down to the lower digits. Checked on a Fairphone 6 with made-up data and a test build of the same code: updated from 1.0.28 with a PIN, a wrong PIN refused, PIN changed, after a restart the old one is refused and the new one opens. On a PC with the phone's system: the lock page on its side at two text sizes with wrong PINs, the wait and the right PIN, and 100 starts with and without a PIN. Not tried: turning the phone itself, a real finger.

## v1.0.28 (2026-12-30)

**Better:** with large text, long titles stay on the screen, a field's text stands in the middle of its row with its whole name above it, and long names in Queries and at Rewrites get more room. On the DNS server page a value that AdGuard Home can't take is now marked at the field itself. "Forgot PIN?" no longer resets anything when the app was unlocked while the phone's password prompt was open, and says so when you closed that prompt. A connected keyboard goes on typing the PIN after such a prompt.

## v1.0.27 (2026-12-29)

**Better:** The rules editor and the phone on its side. "Show" at a possible mistake, and Previous and Next in the search, now bring that line into view, also in a long rule; before, the list stayed where it was. Line numbers stay beside their own line in long lists. What you type in servers and custom rules stays in sight when the keyboard leaves only a low strip of the window.

The Overview keeps its place when the connection notice comes or goes, and long lists of servers and clients keep their last lines when the phone is turned. With large text, headings, the search, notices and questions are shown whole.

Repaired: AdCtrl could close by itself when you left a client's page before the server had answered.

Found by testing on a PC with the phone's system, and checked there with made-up AdGuard Home servers, also with 2000 rules: typing in windows as low as the keyboard leaves, at normal and twice the text size, all pages upright and sideways, and 100 starts in a row. Checked on a Fairphone 6, also with a made-up server: "Show" and the search in the rules, the update from 1.0.26 with an app PIN and a stand-in for the fingerprint reader, a wrong PIN, and changing the PIN. Not tried: a real AdGuard Home server, a real finger, and turning the phone itself. Known: at twice the text size with the phone on its side and the search open, the line found can lie behind the tab bar.

## v1.0.26 (2026-12-28)

**Better:** The app lock's PIN and your saved passwords are kept more carefully. When the phone's storage is full or its keyring doesn't take a new PIN, AdCtrl says so and your old PIN keeps working. Your PIN and passwords also stay when the phone's keyring service, gnome-keyring, is replaced by its successor oo7. A rare case in which the app wouldn't have opened is gone; it was found by reading the code and never seen in AdCtrl. With large text, the question about rules that changed on the server shows its buttons whole.

Found by testing on a PC with the phone's system, and checked there with a stand-in server: a full storage, the change of keyring service, "Forgot PIN?" and 100 starts in a row. Checked on a Fairphone 6 with the same stand-in: the update from 1.0.25 with an app PIN and a fingerprint, a wrong PIN, and changing the PIN. Not tried: a real AdGuard Home server, a real finger.

## v1.0.25 (2026-12-28)

AdGuard Home saves many settings as a whole: your list of rules, a client, the access list, the DNS settings. When somebody changed one of them elsewhere while its page was open in AdCtrl, your next change could overwrite that, going by the code. AdCtrl now reads the server again just before every change and sends only what you changed.

- Were your custom rules changed elsewhere while you were typing, then AdCtrl asks: keep your text, or load the server's rules.
- An answer with a part missing is no longer taken for an empty list. Copying settings to another server could have removed DNS rewrites there, going by the code. Now nothing is copied and it says why.
- The last client on the list of allowed clients can't be blocked any more: with an empty list AdGuard Home lets every client in.
- The Overview and a client's page stay where they are. In 1.0.24 they jumped up after you tapped something low on the page.
- The Overview shows new numbers again when the app missed that your finger went up.
- The "Undo" button goes under a long message, so that it can be read whole. With large text, a question shows its buttons whole too, on two lines when needed.

Tried with a stand-in server, never with a real one: on a PC with the phone's system and on a Fairphone 6, also the update from 1.0.24 with an app PIN and a stand-in fingerprint reader. Not tried with a real finger.

## v1.0.24 (2026-12-27)

Leaving Settings while AdCtrl asked for your finger could still turn fingerprint unlock on. The question now ends when you leave the page. (Seen on a Fairphone 6 with a stand-in fingerprint reader; not tried with a real finger.)

- With large text the keys of the PIN page fit the screen in German.

## v1.0.23 (2026-12-26)

**Fixed:** AdCtrl no longer sends an empty password when it locks while it is loading, or when the saved password is damaged; AdGuard Home could block your phone's address for that. A damaged password is now named as such, and you can enter it again. A password that your server refused isn't sent again by itself any more: AdCtrl keeps it back until you tap Retry or sign in again. In the test on a PC with the phone's system one request went out in three minutes over all tabs. The checks in the background keep it back too: on a Fairphone 6 three checks after a refused password made one request and one notification. When something other than AdGuard Home refuses, such as a proxy's sign-in page, AdCtrl says that it can't reach the server and goes on checking. When the server says that the address is blocked, AdCtrl says so. When the first load fails, you see why and can try again, instead of a spinner that never ends. The app lock stays on when it comes on while you are turning it off. Changing the PIN asks for the current one again when AdCtrl was locked in between. A tap no longer gets lost when the page refreshes while your finger is still down; seen on a Fairphone 6 with the protection switch. A finger that was added to or removed from the phone since you turned on "Unlock with fingerprint" is noticed; that is why AdCtrl asks for your PIN once after this update. A client's pause is ended with the right password, dates follow the phone's language, and with large text pages are no longer cut off at the right edge. Checked with a stand-in server and a stand-in fingerprint reader, most of it on a PC with the phone's system and the main steps on a Fairphone 6; a real AdGuard Home server and a real finger haven't been tried.

## v1.0.22 (2026-12-26)

**Fixed:** When a changed address or sign-in can't be saved, AdCtrl puts the old password back; before, the new password stayed with the old address. With damaged settings, "Confirm changes" stays on while the app lock is on. When a change went out and no answer came, AdCtrl no longer says that it can't reach the server, but that it isn't known whether it was done, also when you change several servers at once. A scheduled pause and the end of a client's pause are still tried again later: doing those twice changes nothing. When something can't be saved, for example because the phone's storage is full, AdCtrl says so. Saving settings to a file no longer cuts an older file short when the phone's storage is full. Turning on "Unlock with fingerprint" asks for your PIN first. Leaving the PIN page in Settings while the PIN is being checked no longer turns anything on or off afterwards. Checked with a stand-in server and a stand-in fingerprint reader on the phone; a real AdGuard Home server and a real finger haven't been tried.

## v1.0.21 (2026-12-25)

**Fixed:** a damaged settings or server file no longer counts as an empty one: AdCtrl says what it couldn't read and keeps that file. The app lock stays on when its file is damaged, and so does read-only mode. Adding, switching or removing a server, read-only mode and an import say so when they couldn't be saved. A planned pause whose saved time or length is damaged is no longer carried out. The PIN keys stay in place when the message above them changes. **New:** short vibrations in the same places as on Android; they follow the phone's feedback setting. Checked on a Fairphone 6 with test servers; nobody has felt the vibrations yet.

## v1.0.20 (2026-12-24)

**Fixed:** the app lock now covers everything of AdCtrl, open dialogs included. After unlocking, what was open and typed is still there.
Fixed: with "Confirm changes" on, tapping the protection switch asked for your PIN before you had picked how long to pause, and the PIN question could come back with buttons that did nothing after a wrong PIN.
Fixed: opening a menu no longer counts as leaving the app, so it doesn't lock AdCtrl.

## v1.0.19 (2026-12-24)

while this phone's keyring doesn't answer, the overview no longer says "Offline", and the shield on the protection card keeps its round shape.
Fixed: with large text the picture at the top of the You page keeps its shape.

## v1.0.18 (2026-12-24)

When the phone's keyring doesn't answer, AdCtrl says so after three seconds instead of waiting for the server, doesn't sign in with an empty password, and goes on by itself as soon as the keyring answers. A PIN that couldn't be checked isn't called wrong and doesn't count as a wrong try, and the app says so when the key behind the PIN is gone. App lock doesn't go off while a saved password can't be read. A wait after wrong PINs goes on while the app is closed and doesn't begin again once it is over. The texts in the app store and the launcher are in Dutch, French and German too.

## v1.0.17 (2026-12-23)

"Forgot PIN?" now erases everything AdCtrl keeps on this phone (servers, saved statistics, settings) and says exactly what goes, as on Android; cut off halfway, it finishes at the next start.

## v1.0.16 (2026-12-23)

The app lock's settings now say correctly that your phone checks the fingerprint.

## v1.0.15 (2026-12-23)

"Forgot PIN?" now asks twice, deletes the passwords, servers and statistics on this phone first and takes the lock off last. If the app is stopped halfway, the reset is finished at the next start, before anything is shown. The page to add your AdGuard Home no longer runs off the screen with large text.

## v1.0.14 (2026-12-22)

**New:** DNS server settings under You: how blocked names are answered and for how long, the rate limit and who is never limited, DNSSEC, no IPv6 answers, EDNS client subnet and the wait for an upstream server. Only what you changed is sent, after a question, because AdGuard Home restarts its DNS server.

## v1.0.13 (2026-12-22)

Messages about a failed connection or a file that cannot be read or written no longer show the system's own text such as "Connection refused (os error 111)": they say what happened in plain words, in English, Dutch, French and German.

## v1.0.12 (2026-12-22)

Tapping the tab you are already on scrolls its list back to the top.

## v1.0.10 (2026-12-16)

The app lock is harder to get around: the PIN is also tied to a secret in the phone's keyring, the lock stays on when its settings file is removed, the app locks when the phone's screen locks, and Forgot PIN asks for the phone's password first. PINs of 10 to 12 digits fit on the lock screen.

## v1.0.9 (2026-12-16)

Final review on a real phone: layout and text fixes (labels no longer cut off, in all four languages), lower idle CPU use where found, and screenshots for GNOME Software. Details in the commits.

## v1.0.8 (2026-12-15)

The floating tab bar sits lower: 12 px above the bottom edge instead of higher up, with lists, mini player, buttons and toasts moved along.

## v1.0.7 (2026-12-15)

Fixes from a security review and testing on a real phone: the app lock checks one PIN at a time (also for Enter on a keyboard), plus app-specific fixes listed in the commits.

## v1.0.6 (2026-12-15)

Full review: memory leaks fixed, lower idle battery use, smoother scrolling with the Android blur, text grows with the system text size, no keyboard popping up on page open, a "Run in the background" switch where the app can run in the background, translations and dates in your language, and many smaller look and stability fixes.

## v1.0.5 (2026-12-14)

Can hand its notifications to NtfyCtrl, the shared ntfy service: one small background process for all Ctrl apps instead of each app staying resident. Notifications look exactly the same. Without NtfyCtrl the app works on its own as before.

## v1.0.4 (2026-12-14)

Screens line up with the Android app: content and top bars 20 px from both edges, no doubled top bar padding.

## v1.0.3 (2026-12-14)

The Ctrl Tonal look of the Android app: colours from one tone (colour from the system accent by default), floating tab bar, new hero, cards, switches and top bars, new app icon, system fonts. Overview hero with live chart and draggable crosshair; easter eggs as on Android.

## v1.0.2 (2026-12-14)

App icon now shows in the app grid right after install.

## v1.0.1 (2026-12-13)

The app could make two encryption keys at once and lose data sealed with the first.

## v1.0.0 (2026-12-13)

First release.
