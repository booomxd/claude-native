# Set up Nimblet

Nimblet is a window for Claude Code. It needs 64-bit Windows 10 (1809) or 11, Claude Code, and an account that can use Claude Code.

## 1. Install Claude Code

Skip this if `claude` already works in a terminal. Otherwise open PowerShell and run Anthropic's installer:

```powershell
irm https://claude.ai/install.ps1 | iex
```

Close PowerShell, open it again, and sign in:

```powershell
claude auth login
```

[Git for Windows](https://git-scm.com/downloads/win) is optional. Claude Code can use its Bash with it, and Nimblet's **Changes** view and branch name need git.

## 2. Install Nimblet

Get one of these from the [latest release](https://github.com/booomxd/nimblet/releases/latest):

- **`nimblet-…-setup.exe`** installs it for you only, without administrator rights, and adds it to the Start menu.
- **`nimblet-…-portable.zip`** needs no installation. Unpack it anywhere and open `nimblet.exe`.

The files are not signed, so Windows may say **Windows protected your PC**. If you trust the download, choose **More info**, then **Run anyway**. To check first that it is the file from the release, compare this with the line in `SHA256SUMS.txt`:

```powershell
Get-FileHash .\nimblet-0.1.0-setup.exe
```

## 3. Start a chat

1. Open Nimblet and choose the folder of your project.
2. Type what you want and press Enter. Shift+Enter starts a new line, and Ctrl+V adds a picture.
3. Claude asks before it changes files or runs commands. Read what is shown, then choose **Allow** or **Deny**. Esc stops a reply.

![A new chat with the model menu open](new-chat.png)

Below the message box you can change the folder, see your usage, and pick the model, its effort and the permission mode. Type `/` for commands.

Whatever you allow really happens in that folder. A chat starts in **Ask first**, but rules you have already set in Claude Code still apply.

## 4. Keep chats in order

Point at a chat and use its **⋯** button, or right-click it, to pin, rename, group or archive it. Right-click a group's name to rename it or take it apart. Click any heading to fold it. The search box looks through names, groups and folders, not through the messages.

![The menu of a chat in the list](organize.png)

Names and groups exist only in Nimblet. The chats themselves stay where Claude Code keeps them, so they also show up in the terminal. Do not carry on with one chat in two places at once.

## Update

Nimblet does not look for updates. Download the new installer and run it over the old version. Your chats and groups are kept.

## Remove

Uninstall **Nimblet** in Windows' Settings, under Apps. Your list of folders, names and groups stays in `%APPDATA%\nimblet`; delete that folder too if you do not want it. Claude Code and its chats are not touched.

## If something is wrong

| What you see | What to do |
|---|---|
| "Claude Code was not found" | Do step 1, then choose **Restart** |
| "You are not logged in to Claude Code" | Run `claude auth login`, then choose **Restart** |
| The window does not open | Update your graphics driver. Nimblet needs OpenGL, which remote desktops and virtual machines may lack |
| Replies stop working after a Claude Code update | Look for a newer Nimblet, or [report it](https://github.com/booomxd/nimblet/issues) |
| "Changes to this list are not saved" | The message names the file. Close Nimblet, then repair or delete it; deleting it loses your names and groups |
