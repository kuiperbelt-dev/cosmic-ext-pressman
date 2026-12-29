<img src="res/dev.kuiperbelt.PrintQueue.svg" alt="" width="96" align="right">

# Print Queue

See what's printing and what's stuck, and pause it or get rid of it, right from the panel. Open the window to move something to the front. If you miss the print queue from the Mac, this is it.

[Manual](docs/MANUAL.md) · [kuiperbelt.dev/print-queue](https://kuiperbelt.dev/print-queue/) · [What's new](CHANGELOG.md)

![The queue window with three printers and six jobs](docs/images/queue.png)

You see the first page of your own jobs, so you know which one is which. You can print a finished job again, send a waiting one to another printer, and get a notification when the printer jams.

## Install

Add my package source once, and you get updates with the rest of your system:

```sh
curl -LO https://apt.kuiperbelt.dev/kuiperbelt-archive.deb
sudo apt install ./kuiperbelt-archive.deb
sudo apt update
sudo apt install cosmic-ext-print-queue
```

After that all my apps are in COSMIC Store too.

If you'd rather not add it, download the `.deb` from the [releases page](https://github.com/kuiperbelt-dev/cosmic-ext-print-queue/releases), open a terminal in the folder it's in, and run:

```sh
sudo apt install ./cosmic-ext-print-queue_*_amd64.deb
```

On Fedora:

```sh
sudo curl -Lo /etc/yum.repos.d/kuiperbelt.repo \
  https://dnf.kuiperbelt.dev/kuiperbelt.repo
sudo dnf install cosmic-ext-print-queue
```

It's for Pop!_OS, Ubuntu 24.04 or newer, Debian 13, and Fedora 44 and 45, on 64-bit Intel and AMD processors. Print Queue is made for COSMIC; the panel icon and the notifications don't work without it.

It shows the printers you've set up on your computer, through CUPS. If you also install [Previewer](https://github.com/kuiperbelt-dev/cosmic-ext-previewer), you can look at all the pages of a job.

## First steps

Add the icon to your panel: in COSMIC Settings, go to Desktop, Panel, Configure panel applets, click **Add applet** and pick **Print Queue**. It shows up while something is printing. The notifications come from it too.

Click the icon to pause or delete a job. **Open queue** opens the window, where you can drag jobs into another order.

| Key | Does |
|---|---|
| Space | Look at the document |
| Delete | Delete the job. **Undo** is there for 8 seconds |
| Ctrl+↑, Ctrl+↓ | Move the job |
| Ctrl+Shift+↑ | Print it next |

## Known limits

- It has been tried with only one real printer, an Epson.
- It doesn't ask for a password. What the print server refuses says **Not allowed**.
- "Page 5 of 12" shows only if your printer reports it.
- Only PDF, PNG and JPEG files show their first page. On Ubuntu 24.04 the system may block that, and you see a file icon.
- A print server other than your own computer is chosen with `CUPS_SERVER`, and the connection isn't encrypted.
- If you quit while a preview is open, Previewer closes too.
- English only.

## Privacy and files

Print Queue doesn't collect anything. It talks to your print server and, while your own job prints, to the printer itself for the page number. The printer is told your user name.

| Where | What |
|---|---|
| `~/.config/cosmic-ext-print-queue/settings.json` | Settings |
| `~/.local/state/cosmic-ext-print-queue/` | Job numbers and printer names, no titles |

Documents you look at are copied to a private folder that is emptied when you log out.

## Build it yourself

You need a current stable [Rust](https://rustup.rs) and these packages:

```sh
sudo apt install build-essential just pkg-config libssl-dev libxkbcommon-dev libwayland-dev \
  bubblewrap poppler-utils
git clone https://github.com/kuiperbelt-dev/cosmic-ext-print-queue
cd cosmic-ext-print-queue
just build-release
sudo just install
```

`tools/build-deb.sh` makes the `.deb`. Run it on Ubuntu 24.04 with Rust installed; it gets the rest with `apt`.

`just test` starts print servers of its own under `/tmp` and never uses yours. It needs `cups`, `cups-client`, `dbus` and `python3`.

## Feedback and contributing

My apps don't phone home, so I only know what you tell me. What broke, what's missing, what gets on your nerves? [Send feedback](https://kuiperbelt.dev/feedback/) or open an [issue](https://github.com/kuiperbelt-dev/cosmic-ext-print-queue/issues). Tell me if you like something, too.

If you like to tinker, it's all here. Take Print Queue apart, build your own version, send me a pull request.

## License

[GPL-3.0-or-later](LICENSE). The package includes some GPL-3.0-only code from COSMIC, so the package as a whole is GPL-3.0. [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) lists everything built into it.

COSMIC is a trademark of System76, Inc. Print Queue is an independent project and is not affiliated with or endorsed by System76.

This project was written with substantial help from AI coding tools, and reviewed and tested by a human.
