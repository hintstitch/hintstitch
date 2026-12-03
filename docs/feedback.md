# Feedback journey

1. A project administrator creates a project and configures the customer app's origin. The public project UUID selects the destination for reports.
2. An app can [confirm its signed-in visitor](visitor-identity.md) and open the toolbar directly. Otherwise, a first-time visitor enters their email and confirms a one-time code. A returning visitor with a valid session can go straight to the toolbar.
3. The visitor selects an element, draws a mark or pins a comment using the Hintstitch SDK toolbar.
4. The visitor adds a comment and reviews the capture. The visitor decides when to send the screenshot and comments to Hintstitch Server.
5. After Hintstitch Server accepts the report, the widget shows a receipt. A configured vision model can ask follow-up questions. If the project has approved repository files, the model can also use them to answer the visitor's questions about the report. With AI enabled, the visitor finalizes the conversation for the team. With AI disabled, submitting the report finalizes it immediately. An email gives the visitor a private link to the report.
6. The team opens the report in its project inbox, views the evidence, replies or changes the status. A follow-up email links to the conversation. The visitor can answer and view progress without creating a team account.
7. When working on a fix, a developer can ask Codex or Claude Code to read the finalized report through the [Hintstitch plugin](plugin.md). The assistant can use the visitor’s comments and any attached screenshot to investigate the issue in the repository.

## In-app history and feedback board

Verified visitors can open **My feedback** in the SDK toolbar or through the host application's feedback-list button. The personal history includes previous reports submitted under the same verified email in this project. Open a report to review its conversation, download files, or reply. The board shows updates the project team has explicitly published.

From a report in the team inbox, choose **Publish to feedback board**, write a title and summary suitable for every verified visitor in the project, preview the entry, and publish. The board displays those two fields and the current report status. Use **Edit board entry** to revise it or **Withdraw board entry** to remove it.

## Session and access boundaries

The project UUID is public. A verified visitor session is scoped to the project and origin. The SDK sends the tab's visitor token directly to the configured server. The widget requests fresh tokens from the app backend for signed-in visitors. Visitors using email codes verify again when their session expires.

Team access is separate and requires project permissions. A personal email link grants access to one report. Its token and the one-time email code are secrets. Capture design must define masking, preview and deletion before enabling recordings.

## Repository context for the feedback assistant

In **Projects**, select a Hintstitch project and open **Code repositories**. Add a repository from GitHub.com or GitLab.com, an optional branch, tag or commit, and up to three text file paths. Without a reference, Hintstitch reads the repository's default branch. Each project can link up to five repositories and approve up to 24 KiB of text in total, with an 8 KiB limit per file. A repository can be linked to several projects, each with its own selection.

For private repositories, supply a read token when you request a preview. Use a fine-grained GitHub token with read-only **Contents** permission on the repository or a GitLab token with `read_repository`. Hintstitch uses the token for the preview request and discards it afterwards. [GitHub token permissions](https://docs.github.com/en/rest/repos/contents#get-repository-content) · [GitLab token scopes](https://docs.gitlab.com/api/repository_files/#available-scopes-for-personal-access-tokens)

Review the exact file contents before you approve them. The configured AI provider receives the approved text for this project's feedback, and answers may reveal information from it to visitors. Approve only files whose contents can be shared with both. Hintstitch keeps the approved file versions until you preview and approve a new version or remove the link. Removing a link stops sending those files as context. Answers already recorded in feedback conversations remain available.

## Runnable workflow

A bootstrapped administrator creates an HTTPS project and invites team members in the Hintstitch Server web interface. Selecting an element, starting a drawing or opening a new comment automatically captures the visible viewport. The pen draws directly on the masked image at viewport size, with a color picker in the toolbar. The renderer masks form fields, editable content, embedded surfaces and elements marked private before the visitor reviews the PNG. The draft stays in memory and the visitor can remove the image or draw on it before submission.

Team members can read screenshots, change the report between Open, In progress and Resolved, and reply from the inbox. Each team reply emails a private link. The visitor can read the conversation and respond using that link. The capture workflow and HTTP contract cover still images.

### Let the assistant inspect the reported build

In **Projects**, select the application and open **Source from deployed builds**. Enter the repository URL, authorize whole-repository access for visitor answers, and store the one-time token as a masked CI secret. Use a separate project for each deployment audience. A visitor can supply a known build ID for that audience. Only connect repositories whose contents may inform visitor answers and may be sent to the configured AI provider.

Build the application from a clean checkout and embed a unique build ID in its bundle using the SDK's `buildId` option. Before deploying, run the publisher with the same ID. The following example assumes the Hintstitch publisher is available on the CI runner and the current directory is the application checkout:

```sh
export VITE_HINTSTITCH_BUILD_ID="$CI_PIPELINE_ID"
npm run build
# Set HINTSTITCH_BUILD_TOKEN through the CI secret store.
publish-build --server "$HINTSTITCH_SERVER" --project "$HINTSTITCH_PROJECT" \
  --repository "$CI_PROJECT_URL" --build "$VITE_HINTSTITCH_BUILD_ID" --commit "$CI_COMMIT_SHA"
```

GitHub Actions callers can use the composite action at the root of the server repository, pinned to a reviewed commit. Supply its server, project, repository, build, commit and token inputs from a trusted deployment job. It needs the application checkout, Python 3 and Git. The publisher reads Git objects directly. The server verifies object hashes and tree membership and publishes each build in one transaction. Repeating an active upload with the same build ID and commit succeeds. Republishing an expired registration returns HTTP 410. Use a fresh build ID when rebuilding for rollback. A different commit with the same ID is rejected.

When feedback arrives, the server pins the report to the registered build. The assistant may list, search and read its text on demand. A missing build ID, unknown build or changed project origin prevents access. In this mode the assistant skips the project's separately approved file snapshots. Binary files, symlinks, LFS pointers and submodules are listed by type. Their contents are unavailable. A build may contain up to 20,000 tree entries and 24 MiB of file contents, and a project can register 64 builds per 30-day window. Source expires after 30 days. The hourly cleanup deletes expired file contents while preserving build registrations. Disconnecting waits for source requests already being dispatched, purges the source and invalidates the upload credential. Previously registered build IDs stay reserved for the project, including after reconnecting a repository. Reports accepted in build-source mode keep that policy when source is unavailable.

## Feedback attachments

With a server advertising `Hintstitch-Attachment-Version: 1`, visitors can attach PNG, JPEG, WebP, PDF, DOCX, XLSX, UTF-8 TXT or CSV files during review. Choose up to five nonempty files, up to 10 MiB per file and 20 MiB combined. Attached images are originals and may contain private content. Viewport capture masking applies only to the SDK screenshot. Team and visitor replies support the same files, including file-only replies. Files are visible to participants with report access and are excluded from AI, plugin and email payloads.
