# Feedback journey

1. A project administrator creates a project and configures the customer app's origin. The public project ID selects the destination for reports.
2. On the first click of the feedback button, a visitor enters their email and confirms a one-time code. A returning visitor with a valid session can go straight to the toolbar.
3. The visitor selects an element, draws a mark or starts a short interaction recording. The active tool shows its name. During recording, elapsed time and Stop stay visible.
4. The visitor adds a comment and reviews the capture. An agent can ask a clarifying question while the report is still a draft. The visitor decides when to submit.
5. After the server accepts the report, the widget shows a receipt. An email gives the visitor a private link to the report.
6. The team opens the report in its project inbox, views the evidence, replies or changes the status. A follow-up email links to the conversation. The visitor can answer and view progress without creating a team account.

## Session and access boundaries

The project ID is public. A verified visitor session is scoped to the project and origin. The proposed integration exposes session endpoints through a same-origin route on the customer app so the server can set a Secure, HttpOnly cookie. A cross-origin script alone cannot set an HttpOnly cookie on that origin. A missing or expired session triggers email verification again.

Team access is separate and requires project permissions. A personal email link grants access to one report. Its token and the one-time email code are secrets. Capture design must define masking, preview and deletion before enabling recordings.

## Runnable workflow

A bootstrapped administrator creates an HTTPS project and invites team members through the dashboard. Selecting an element, starting a drawing or opening a new comment automatically captures the visible viewport. The pen draws directly on the masked image at viewport size, with a color picker in the toolbar. The renderer masks form fields, editable content, embedded surfaces and elements marked private before the visitor reviews the PNG. The draft stays in memory and the visitor can remove the image or draw on it before submission.

Team members can read screenshots, change the report between Open, In progress and Resolved, and reply from the inbox. Each team reply emails a private link. The visitor can read the conversation and respond using that link. The current capture workflow and HTTP contract cover still images. Session recording and agent clarification remain future product work.
