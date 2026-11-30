# A5: Google Drive behavior details

This Phase A experiment reuses the [desktop A1 probe](../a1-drive/README.md). Run it with the same two Desktop app JSON files from the original project and the same dedicated test account.

```sh
python3 ../a1-drive/probe.py "/path/to/client-a.json" "/path/to/client-b.json" --a5
```

After the same-project read control, the probe checks whether the server's SHA-256 checksum matches the synthetic content. It then looks for a strong ETag on metadata or media. If a second client can update the synthetic file and a fresh read shows a new tag, it first tries a media PATCH with the current tag as a control. Only after the current-tag write is verified does it try the stale tag. It reads back the bytes to distinguish rejection from a stale overwrite.

For the website test, the probe opens the synthetic Drive folder and creates a temporary text file on disk. Using the dedicated account, upload that exact file into the open folder with **New → File upload**, wait for the upload to finish, then return to Terminal. Wait for the new file beginning with `psc-a5-web-` to appear alongside the API-created `probe-*.txt` file. Type the exact newly uploaded filename from the website into Terminal. The probe only queries the two clients after that confirmation. Use `skip` if the web step cannot be completed. To repeat only the website check, replace `--a5` with `--a5-web-only`.

Only synthetic files are used. The probe leaves the test folder for inspection and removes the local temporary upload file after the interactive step. Report only the lines that start with `A5`, without file paths or account details.

## Evidence

The owner ran A5 on macOS on 2026-11-30. Drive returned a SHA-256 checksum matching the synthetic bytes. Neither metadata nor media returned a strong ETag, so the conditional PATCH was skipped. The initial website screenshot showed only the API-created control file. The zero list counts from that first run are inconclusive for the website upload. In the corrected follow-up, the owner confirmed the exact uploaded filename in the browser. Client A and client B each returned zero matches on all three list attempts within the short observation window. That browser-uploaded file was not discoverable through either client's `drive.file` listing during the run, even in the app-created test folder. The follow-up did not test a picker, explicit access grants, or delayed indexing. Google lists SHA-256 as available for some files stored in Drive. Its file update reference describes the media PATCH endpoint. If-Match behavior on this specific path is an experimental question.

For A6, treat checksum support as observed for this test file and conditional overwrite protection as unverified on the tested path. A checksum comparison alone cannot prevent a change between the check and the write. Design any web-upload import around an explicit file selection or separately verified access rather than assuming folder membership grants visibility.

Official references checked 2026-11-30: [Drive file metadata](https://developers.google.com/workspace/drive/api/reference/rest/v3/files), [file update](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/update), [file listing](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/list).
