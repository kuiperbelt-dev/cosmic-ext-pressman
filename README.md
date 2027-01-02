<img src="https://raw.githubusercontent.com/kuiperbelt-dev/cosmic-ext-pressman/main/res/dev.kuiperbelt.Pressman.svg" alt="" width="96" align="right">

# Pressman

A print manager for COSMIC. Add and set up printers, check their ink, manage what is printing and what is waiting, and print envelopes with addresses from your contacts.

[Manual](https://github.com/kuiperbelt-dev/cosmic-ext-pressman/blob/main/docs/MANUAL.md) · [kuiperbelt.dev/pressman](https://kuiperbelt.dev/pressman/) · [What's new](https://github.com/kuiperbelt-dev/cosmic-ext-pressman/blob/main/CHANGELOG.md)

![The queue window with three printers and six jobs](https://raw.githubusercontent.com/kuiperbelt-dev/cosmic-ext-pressman/main/docs/images/queue.png)

A panel icon shows the current job, with pause and delete. You see the first page of your own jobs, so you know which one is which. You can print a finished job again, send a waiting one to another printer, and get a notification when the printer jams.

**+ Add printer** finds printers on the network or on a cable, and **Setup** has paper, sides, color, ink levels and a test page that shows colors, sharpness and true size. Jobs can be held, released, reordered, moved and deleted. **File > Print envelope…** takes an address you type or one from your contacts, and a picture shows how to put the envelope in.

Pressman was called Print Queue before. Your settings and saved addresses come along.

## Install

For Pop!_OS, Ubuntu 24.04 or newer, Debian 13, and Fedora 44 and 45, on 64-bit Intel and AMD processors. Pressman is made for COSMIC; the panel icon and the notifications don't work without it.

On Pop!_OS, Ubuntu and Debian, add my package source once, and you get updates with the rest of your system:

```sh
wget https://apt.kuiperbelt.dev/kuiperbelt-archive.deb
sudo apt install ./kuiperbelt-archive.deb
sudo apt update
sudo apt install cosmic-ext-pressman
```

After that all my apps are in COSMIC Store too.

On Fedora:

```sh
sudo curl -Lo /etc/yum.repos.d/kuiperbelt.repo \
  https://dnf.kuiperbelt.dev/kuiperbelt.repo
sudo dnf install cosmic-ext-pressman
```

To install without the package source, download the `.deb` from the [releases page](https://github.com/kuiperbelt-dev/cosmic-ext-pressman/releases), open a terminal in that folder and run `sudo apt install ./cosmic-ext-pressman_*_amd64.deb`. The Fedora `.rpm` is on the same page.

It works with the printers of CUPS, the printing system of your computer. If you also install [Previewer](https://github.com/kuiperbelt-dev/cosmic-ext-previewer), you can look at all the pages of a job.

## First steps

Add the icon to your panel: in COSMIC Settings, go to Desktop, Panel, Configure panel applets, click **Add applet** and pick **Pressman**. It shows up while something is printing. The notifications come from it too.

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
- Another computer's print server can only be chosen with the `CUPS_SERVER` variable, and the connection isn't encrypted.
- If you quit while a preview is open, Previewer closes too.
- English only.

## Privacy and files

Pressman doesn't collect anything. It talks to your print server and, while your own job prints, to the printer itself for the page number. The printer is told your user name.

While the envelope window is open, it reads your address books to offer people for To. It can't change them, and keeps nothing but the addresses you printed.

| Where | What |
|---|---|
| `~/.config/cosmic-ext-pressman/settings.json` | Settings |
| `~/.config/cosmic-ext-pressman/envelope.json` | Envelope addresses, and how each printer takes envelopes |
| `~/.local/state/cosmic-ext-pressman/` | Job numbers and printer names, no titles |

Documents you look at are copied to a private folder that is emptied when you log out.

## Build it yourself

You need a current stable [Rust](https://rustup.rs) and these packages:

```sh
sudo apt install build-essential just pkg-config libssl-dev libxkbcommon-dev libwayland-dev \
  bubblewrap poppler-utils
git clone https://github.com/kuiperbelt-dev/cosmic-ext-pressman
cd cosmic-ext-pressman
just build-release
sudo just install
```

## Feedback and contributing

My apps don't phone home, so I only know what you tell me. What broke, what's missing, what gets on your nerves? [Send feedback](https://kuiperbelt.dev/feedback/) or open an [issue](https://github.com/kuiperbelt-dev/cosmic-ext-pressman/issues). Tell me if you like something, too.

If you like to tinker, it's all here. Take Pressman apart, build your own version, send me a pull request.

## License

[GPL-3.0-or-later](https://github.com/kuiperbelt-dev/cosmic-ext-pressman/blob/main/LICENSE). The package includes some GPL-3.0-only code from COSMIC, so the package as a whole is GPL-3.0. [THIRD-PARTY-LICENSES.md](https://github.com/kuiperbelt-dev/cosmic-ext-pressman/blob/main/THIRD-PARTY-LICENSES.md) lists everything built into it.

COSMIC is a trademark of System76, Inc. Pressman is an independent project and is not affiliated with or endorsed by System76.

This project was written with substantial help from AI coding tools, and reviewed and tested by a human.
