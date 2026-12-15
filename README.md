# AdCtrl for Linux phones

A native GTK4/libadwaita version of [AdCtrl](https://github.com/VoidedKN0X/AdCtrl), the app that
controls your [AdGuard Home](https://github.com/AdguardTeam/AdGuardHome) DNS server, for Linux
phones (postmarketOS/Alpine, Phosh). Written in Rust against AdGuard Home's REST API, with the
Android app's **Ctrl Tonal** look: every screen built from deep tones of one colour family (soft
light ones in light mode) taken from your phone's accent colour or AdCtrl's own green, solid
rounded cards, a floating pill tab bar that blurs what scrolls under it and the system's own fonts. No Android runtime, no
emulation, no web view.

## Install on your phone (postmarketOS / Alpine, aarch64)

Download `AdCtrl-Linux-<version>-aarch64-alpine.tar.gz` from the
[latest release](https://github.com/VoidedKN0X/AdCtrl-Linux/releases/latest), then on the phone:

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring
tar xzf AdCtrl-Linux-*-aarch64-alpine.tar.gz && cd AdCtrl-Linux-*-aarch64-alpine
sh install.sh
```

Open AdCtrl and enter the address you open AdGuard Home's web interface on (like
`https://adguard.example.com` or `192.168.1.2:3000`; without `http://` AdCtrl uses HTTPS), and the
username and password you sign in with there. AdGuard Home v0.107.37 or newer.

## Features

Everything AdCtrl for Android does, on a Linux phone:

**Overview**: the share of queries blocked as one big number that counts up, with a "live" chip
and a chart that draws itself in, a protection card in the accent colour with its switch with pause for
30 seconds up to 8 hours (with a countdown) or until turned back on, **pause at a set time** (once
or every day, sent by the phone; AdGuard Home switches protection back on by itself), statistics
for the last day to 90 days, queries vs. blocked over time, top domains, blocked domains, clients
and upstreams (tap a domain or client to see its queries), the attention list (protection paused
or off, filtering off, failing filter lists, updates, statistics off), server info, clearing the
DNS cache, checking for and installing AdGuard Home updates, and the last known state (stored
encrypted) when the server can't be reached.

**Queries**: the live query log with search, filters (blocked, allowed, processed, rewritten,
malware, adult) and infinite scroll, the matched rule and list for every answer, everything about
a query (answer, upstream answer, timing, upstream, cache, DNSSEC, client, protocol, whois), and
**Block this domain** / **Allow this domain** (also **for this client only**) for one host, the
host and its subdomains or the whole domain: the exact rule is shown before saving, your own
opposite rules are offered for removal, all servers at once if you like, and **Undo** puts your
rules back. **Check host** shows how AdGuard Home would answer any domain, for a client and query
type.

**Filters**: filtering on/off and the update interval, blocklists and allowlists (add with 45
well-known lists to pick from, rename, change address, switch on/off, remove, update now), the
custom rules editor with line numbers, highlighting, search, mistake hints with fixes, and a look
at the added and removed lines before saving (unsaved edits are kept while switching tabs),
blocked services with search and a pause schedule per weekday, DNS rewrites (add, change, delete,
switch on/off one by one or all), and safe browsing, parental control and safe search per engine.

**Clients**: every device, the ones you added and the ones AdGuard Home found, with search,
filters and query counts; one client's activity (its newest 500 queries, never stored), most
queried and most blocked domains, its own settings (filtering, safe browsing, parental control,
safe search, blocked services, upstreams, query log and statistics), adding a found device as a
client, changing name, addresses and tags, blocking a device entirely through the access list
(also in allowlist mode), and a **temporary pause for one device** (10 minutes to 8 hours; blocking
comes back by itself).

**You**: servers (switch, add, change address or sign-in, read-only mode, remove), **Copy
settings to another server** (compare, then make the other server match: lists, rules, rewrites,
blocked services, protection switches and clients, after a confirmation), **Upstream DNS**
(upstream, fallback, bootstrap and private reverse DNS servers, upstream mode, cache, with
**Test upstreams** before applying), **Query log and statistics** (on/off, how long they're kept,
anonymised IPs, clear and reset), **Encryption** status with the days the certificate has left,
and **DHCP** leases and static leases when AdGuard Home's own DHCP server is on.

**Notifications**: AdCtrl's own background checks every 15 to 120 minutes (protection turned off,
paused longer than expected, server unreachable, filter lists not updating, AdGuard Home updates),
**push through ntfy** (AdCtrl subscribes to its own secret ntfy topic; anything that posts to the
push address, such as a cron job on your router, makes it check at once), a live countdown while
protection is paused, and a notification if a device's pause couldn't be ended.

**Safe by design**: AdCtrl only connects to the servers you added (every other address is refused,
redirects are never followed), plain HTTP only for addresses on your own network or Tailscale (or AdGuard Home
running on the phone itself) after a warning, trust-on-first-use pinning of self-signed certificates by their SHA-256 fingerprint,
read-only mode, passwords in the keyring, the **app lock** with its own PIN (600,000 rounds of
PBKDF2; your server passwords are sealed with it while AdCtrl is locked), fingerprint unlock
through fprintd, a wait after wrong PINs that survives restarts, "lock again" after 0 to 60 minutes
away or only at restart, **Confirm changes** before anything changes on a server, and "Forgot PIN?".

**Everything else**: export and import of AdCtrl's settings and server list (the Android app's file
format; passwords and certificates are never in the file), the app shortcuts as launcher actions
(Pause protection, Query log, Search the query log, Blocked queries), System/Light/Dark/Black
themes, **Colour from wallpaper** (all tones from the phone's accent colour; on by default),
**Reduce transparency**, **Live countdown**, tablet layout, two small easter eggs, and English,
Dutch, French and German following the phone's language.

### Push through ntfy

Turn on **Check in the background** and **Check when ntfy pushes** under Settings › Notifications,
enter your ntfy server (or `https://ntfy.sh`) and tap **Push address** to copy it. Treat it like a
password. On an OpenWrt router running AdGuard Home, one cron line checks every 5 minutes:

```sh
*/5 * * * * uclient-fetch -q -O /dev/null --post-data=check 'https://ntfy.example.com/upAbC123?up=1'
```

## Build

```sh
scripts/make-sysroot.sh                          # once: the phone's libraries (Alpine aarch64)
scripts/build-phone.sh --release                 # cross-build for the phone
PHONE=user@172.16.42.1 scripts/install-phone.sh  # build and install into the phone's ~/.local
scripts/make-release.sh                          # the release tarball
cargo run                                        # run on this computer for testing
python3 -I scripts/make-icon.py <AdCtrl>/app/src/main/res/ data/icons/com.vknxworks.AdCtrl.png night
```

Translations come from the Android app's strings: `python3 -I scripts/i18n.py table . <AdCtrl>/app/src/main/res`
(with `data/i18n/manual-*.json` for the Linux-only wording).

License: GPL-3.0-only, like AdCtrl.

For checking screens without touching real data: `ADCTRL_TEST=1` runs a separate instance (its own
app id and keyring items); `ADCTRL_TAB`, `ADCTRL_PAGE`, `ADCTRL_SECTION`, `ADCTRL_OPEN`,
`ADCTRL_FILL`, `ADCTRL_SCROLL` and `ADCTRL_EGG=404|confetti` open screens directly or play an easter egg. In builds with the `testhooks` feature, `ADCTRL_TEST_FRAMES=<seconds>` scrolls the open tab's list for 4 s after that many seconds and prints the frame times; `CTRL_BLUR=0` turns the blur off and `CTRL_BLUR_RADIUS=<dp>` changes its radius (44 dp, as on Android).

Not possible on Phosh: **Hide in screenshots** and **Hide in recent apps** (apps can't hide
themselves from screenshots or the app switcher there), the Android battery-optimisation advice
(Linux has no per-app battery limits; AdCtrl keeps running in the background and starts at login
while background checks or timed jobs need it), Android 16 Live Updates in the status bar (the live
countdown is a regular notification), the blur under the Overview's header (with it next to the
tab bar's, scrolling the Overview runs at about 83 frames a second on the FP6 instead of 99, so the
header is solid), the
wallpaper's full Material You scheme (Phosh offers one accent colour, so "Colour from wallpaper"
works the tones out from it, as Android does for its own colour), hiding notification text on the lock screen (that's Phosh's
own setting), confirming "Forgot PIN?" with the phone's screen lock (no such prompt for apps), and
the Android Keystore/StrongBox (passwords and keys live in the keyring, gnome-keyring, instead). On
Android the ntfy app receives pushes; here AdCtrl subscribes to the ntfy server itself, so it does
connect to the ntfy server you enter.
