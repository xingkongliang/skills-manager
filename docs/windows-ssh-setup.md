# SSH access to a Windows machine over Tailscale

Tested on 2026-12-27: Windows 11 build 26300 (x64), `Microsoft.OpenSSH.Preview` 10.4.0.0, from Linux. The steps come from one setup and have not been run start to finish on a clean PC.

Replace:

- `<SOURCE_IP>`: Tailscale address of the machine that connects (`tailscale ip -4` on it)
- `<WINDOWS_IP>`: Tailscale address of the Windows machine
- `<WINDOWS_USER>`: the part after `\` in the output of `whoami` on Windows
- `<PUBLIC_KEY>`: the full line in `windows_ed25519.pub`

## 1. On the source: create a key

```sh
ssh-keygen -t ed25519 -f ~/.ssh/windows_ed25519
cat ~/.ssh/windows_ed25519.pub
```

## 2. On Windows: PowerShell as administrator

Install the server and start it with Windows:

```powershell
winget install --id Microsoft.OpenSSH.Preview --exact
Set-Service sshd -StartupType Automatic
Start-Service sshd
```

Open port 22 to the source only. The installer adds its own rule, which allows any device on networks marked Private. Windows can mark Tailscale as Private, so turn that rule off:

```powershell
New-NetFirewallRule -Name sshd-tailscale -DisplayName "SSH over Tailscale" -Direction Inbound -Protocol TCP -LocalPort 22 -RemoteAddress <SOURCE_IP> -Action Allow
Disable-NetFirewallRule -DisplayName "OpenSSH SSH Server Preview (sshd)"
```

Allow the key. This is for an administrator account, and the key gets administrator access:

```powershell
$k = "$env:ProgramData\ssh\administrators_authorized_keys"
Add-Content $k "<PUBLIC_KEY>"
icacls $k /inheritance:r /grant "*S-1-5-32-544:F" /grant "*S-1-5-18:F"
```

For a standard account, the key goes in `C:\Users\<WINDOWS_USER>\.ssh\authorized_keys` instead (not tested).

## 3. Check

On Windows, `sshd` should be `Running` and `Automatic`, and `sshd-tailscale` should be the only rule that is `True`:

```powershell
Get-Service sshd | Select-Object Name, Status, StartType
Get-NetFirewallPortFilter | Where-Object LocalPort -eq 22 | Get-NetFirewallRule | Select-Object Name, DisplayName, Enabled
```

On the source, this prints the Windows account name:

```sh
ssh -i ~/.ssh/windows_ed25519 -o IdentitiesOnly=yes <WINDOWS_USER>@<WINDOWS_IP> whoami
```

To use the key without `-i`, as `skills-manager-cli replicas add windows` does, add this to `~/.ssh/config` on the source:

```sshconfig
Host windows
    HostName <WINDOWS_IP>
    User <WINDOWS_USER>
    IdentityFile ~/.ssh/windows_ed25519
    IdentitiesOnly yes
```

## Problems seen

| Problem | Cause or fix |
| --- | --- |
| `Get-WindowsCapability`: `Class not registered` | The Windows feature commands failed in this PowerShell. Use winget. |
| `dism /Add-Capability`: `0x800f081f` | Windows could not find its own OpenSSH files on this build. Use winget. |
| `Cannot find any service with service name 'sshd'` | The server is not installed. Run the winget command. |
| SSH times out | `sshd` is not running, or no firewall rule allows the source. Run the checks above. |
| The installer's firewall rule is still on | Run the `Disable-NetFirewallRule` line again as administrator, then check. Check after an OpenSSH update too. |
| `winget` is not recognized over SSH | It was not on the PATH of the SSH session. Run it on the machine itself. |

## Undo (not tested)

```powershell
Remove-NetFirewallRule -Name sshd-tailscale
winget uninstall --id Microsoft.OpenSSH.Preview --exact
```

Then delete the key's line from `administrators_authorized_keys`.
