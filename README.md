# Print Queue

See what is printing and what is waiting, on the COSMIC desktop. A queue window and an icon in the panel,
for printers set up in CUPS, the printing system Linux shares with macOS.

![The queue window](docs/images/queue.png)

- Hold, release, reorder and delete jobs, with Undo
- Pause and resume printers
- Finished jobs with "Print again"
- A picture of the first page of your own jobs
- Preview or open your own documents
- Notifications for printer trouble and finished printing

The [manual](docs/MANUAL.md) explains each of these.

## Install

Download the `.deb` from the
[releases page](https://github.com/prestonbrown/cosmic-ext-print-queue/releases), then:

```sh
sudo apt install ./cosmic-ext-print-queue_*.deb
```

The package is built for x86_64 on Ubuntu 24.04, and also installs on Debian 13. 

For the panel icon and notifications, open COSMIC Settings, then Desktop, Panel, Configure panel applets.
Click **Add applet** and add **Print Queue**.

## Known limits

- It does not ask for a password. What the server refuses says "Not allowed".
- Another print server is reached without encryption, and is chosen only with `CUPS_SERVER`.
- On Ubuntu 24.04 the system may block page pictures. Jobs then show a file icon and no page count.
- Only PDF, PNG and JPEG files have page pictures.
- Quitting while a preview was open closes Previewer, also when it now shows another program's file.
- English only.

## Privacy

Print Queue connects to your print server. While your own job prints, it also asks the printer for the page
number, and tells it your user name. Job titles are not sent anywhere or written to the log. Its saved
files hold job numbers and printer names. Documents you preview or open are copied, under the job's title,
to a private folder that is emptied when you log out.

## Build from source

Needs a current Rust, `just`, `libssl-dev`, `libwayland-dev`, `libxkbcommon-dev` and `pkg-config`.

```sh
just build-release
sudo just install
```

Page pictures and page counts need `bubblewrap` and `poppler-utils`.

`just test` needs `cups`, `cups-client`, `dbus`, `bubblewrap`, `poppler-utils` and `python3`. It starts its
own print servers under `/tmp` and never uses yours.

GPL-3.0-or-later.
