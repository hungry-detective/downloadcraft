# Code signing policy

Windows builds of Download Craft (the program and its installer, for x64,
ARM64 and 32-bit Windows) are signed so that Windows shows who made them
instead of "Unknown publisher".

Free code signing provided by [SignPath.io](https://about.signpath.io),
certificate by [SignPath Foundation](https://signpath.org).

## What is signed

- Only files built from this repository's source by its GitHub Actions
  workflow (`.github/workflows/portable.yml`), for a release tag (`v*`).
  Nothing built on a personal computer is signed.
- `download_craft.exe` and the Windows installer
  (`DownloadCraft-<version>-windows-<cpu>-setup.exe`).
- Every signing request is approved by hand by an approver below before
  SignPath signs it.

Tools the app downloads when they are needed (yt-dlp, FFmpeg, Deno) come
from their own projects and keep their own signatures, or none: they are
not signed with this certificate.

## Team

- Committers and reviewers: [hungry-detective](https://github.com/hungry-detective)
- Approvers: [hungry-detective](https://github.com/hungry-detective)

## Privacy

Download Craft sends nothing to its makers: it has no telemetry, no
analytics and no accounts.

What it connects to on its own:

- **GitHub**, to check for a new version of Download Craft and, when you
  choose to update, to download it. The update check can be turned off in
  Settings.
- **GitHub and the tools' own sites**, to download yt-dlp, FFmpeg or Deno
  the first time a download needs one, and to keep the app's own copies
  up to date (not when you pick your own copy).
- **The sites you download from**, when you ask for a download.
- **YouTube**, for channels and playlists you follow in the app: at start
  and every six hours, to find new videos.

The browser extension talks only to the Download Craft program on the same
computer (native messaging). Phone pairing, "Send to another computer" and
remote control talk only to the computers you pair.

A problem report opens as a filled-in GitHub issue in your browser:
nothing is sent unless you submit it there.

## Reporting a problem with a signed file

If a file signed with this certificate looks wrong (not built from this
repository, or harmful), open an issue at
https://github.com/hungry-detective/downloadcraft/issues or write to
SignPath Foundation (https://signpath.org).

## For maintainers: turning signing on

1. Apply at https://signpath.org/apply (open-source project, MIT
   license, released builds already on GitHub). SignPath Foundation
   checks the project and creates an organization for it in SignPath.
2. In SignPath, create the project `downloadcraft` linked to this GitHub
   repository, with two artifact configurations:
   - `program`: the GitHub artifact is a zip holding `download_craft.exe`:

     ```xml
     <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
       <zip-file>
         <pe-file path="download_craft.exe">
           <authenticode-sign />
         </pe-file>
       </zip-file>
     </artifact-configuration>
     ```

   - `installer`: the zip holds one `*-setup.exe`:

     ```xml
     <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
       <zip-file>
         <pe-file path="*-setup.exe">
           <authenticode-sign />
         </pe-file>
       </zip-file>
     </artifact-configuration>
     ```

   and the signing policy `release-signing` (the Foundation's certificate,
   manual approval).
3. Create a CI user in SignPath with submitter rights on that policy and
   save its API token in GitHub as the secret `SIGNPATH_API_TOKEN`
   (Settings → Secrets and variables → Actions → Secrets).
4. Save the organization ID as the variable `SIGNPATH_ORGANIZATION_ID`
   (same page, Variables). If the project or policy slug differs from the
   names above, set `SIGNPATH_PROJECT_SLUG` / `SIGNPATH_POLICY_SLUG` too.
5. Test first: run "Desktop packages" by hand with **test_sign** ticked
   (`gh workflow run "Desktop packages" -f test_sign=true`). It signs with
   SignPath's test certificate (policy `test-signing`, no approval), so
   the files carry a signature Windows does not trust yet. When that run
   is green, tell SignPath Foundation; they order the real certificate,
   and `release-signing` becomes valid.
6. The next release tag sends six signing requests (program and installer
   for x64, ARM64 and 32-bit); approve them in SignPath within an hour,
   or the Windows builds fail and the release is not published.
