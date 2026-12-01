# Feedback journey

1. A project administrator creates a project and configures the customer app's origin. The public project UUID selects the destination for reports.
2. An app can [confirm its signed-in visitor](visitor-identity.md) and open the toolbar directly. Otherwise, a first-time visitor enters their email and confirms a one-time code. A returning visitor with a valid session can go straight to the toolbar.
3. The visitor selects an element, draws a mark or pins a comment using the Hintstitch SDK toolbar.
4. The visitor adds a comment and reviews the capture. The visitor decides when to send the screenshot and comments to Hintstitch Server.
5. After Hintstitch Server accepts the report, the widget shows a receipt. A configured vision model can ask follow-up questions. If the project has approved repository files, the model can also use them to answer the visitor's questions about the report. With AI enabled, the visitor finalizes the conversation for the team. With AI disabled, submitting the report finalizes it immediately. An email gives the visitor a private link to the report.
6. The team opens the report in its project inbox, views the evidence, replies or changes the status. A follow-up email links to the conversation. The visitor can answer and view progress without creating a team account.
7. When working on a fix, a developer can ask Codex or Claude Code to read the finalized report through the [Hintstitch plugin](plugin.md). The assistant can use the visitor’s comments and any attached screenshot to investigate the issue in the repository.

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
