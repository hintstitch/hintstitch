# Run Hintstitch Server on Google Cloud Run

Hintstitch Server runs its web interface, Rust API, mail worker and MCP endpoint in one container. Cloud SQL for PostgreSQL stores reports, images, conversations and sessions. Secret Manager holds credentials and the stable encryption key. The pilot uses one always-on instance so queued email can be sent between requests. Cloud Run, Cloud SQL, builds and image storage incur charges.

You need a Google Cloud project with billing, the gcloud CLI, Bash, Python 3 and an SMTP relay supporting STARTTLS. The deploying identity needs permission to build and deploy containers, administer the new database and secrets, and act as the runtime service account. Run the commands in Bash from the [Hintstitch Server repository](https://github.com/hintstitch/hintstitch). Choose new resource names on first install.

## 1. Set your deployment values

```bash
export PROJECT=your-gcp-project
export REGION=europe-west4
export SERVICE=hintstitch
export SECRET_PREFIX=$SERVICE
export INSTANCE_CONNECTION_NAME="$PROJECT:$REGION:$SERVICE"
export RUNTIME_ACCOUNT="$SERVICE@$PROJECT.iam.gserviceaccount.com"
export IMAGE="$REGION-docker.pkg.dev/$PROJECT/$SERVICE/server:0.2.0"
export HINTSTITCH_ADMIN_EMAIL=you@company.example
export HINTSTITCH_PROJECT_ID="$(uuidgen | tr '[:upper:]' '[:lower:]')"
export HINTSTITCH_PROJECT_NAME=Pilot
export HINTSTITCH_APP_ORIGIN=https://app.company.example
export HINTSTITCH_SMTP_HOST=smtp.company.example
export HINTSTITCH_SMTP_PORT=587
export HINTSTITCH_SMTP_USER=feedback@company.example
export HINTSTITCH_SMTP_FROM=feedback@company.example
```

## 2. Provision and deploy

Enable the listed APIs once in the target project. Then run the setup helper. It creates the dedicated service account, Artifact Registry repository, small PostgreSQL instance, database and credentials. It grants Cloud SQL access to the runtime account and Secret Manager access on the individual secrets. If SMTP authentication is configured it prompts for the relay password. Existing secrets are reused on retries.

```bash
gcloud services enable run.googleapis.com sqladmin.googleapis.com artifactregistry.googleapis.com cloudbuild.googleapis.com secretmanager.googleapis.com iam.googleapis.com --project="$PROJECT"
PUBLIC_ACCESS=1 ./scripts/setup-cloud-run
```

Choose a fresh service/resource name for a new installation. Keep the service name and `HINTSTITCH_PROJECT_ID` when rerunning setup. The initial compile and Cloud SQL provisioning can take several minutes. The smallest shared-core tier is intended for pilots. Keep the database backups and master key recoverable together.

For an **existing infrastructure** deployment, provide the runtime account, Cloud SQL connection name and image using the exports above. The database role needs permission to run migrations in its dedicated database. The runtime account needs Cloud SQL Client plus Secret Accessor on the following secrets.

| Secret suffix under `$SECRET_PREFIX-` | Value |
| --- | --- |
| `database` | SQLx URL such as `postgresql://hintstitch:PASSWORD@localhost/hintstitch?host=/cloudsql/PROJECT:REGION:INSTANCE` with the password URL-encoded |
| `master` | Base64 of 32 random bytes, with no trailing newline |
| `smtp` | Relay password, required when `HINTSTITCH_SMTP_USER` is set |

To rebuild and deploy only the service:

```bash
gcloud builds submit . --config=deploy/cloudbuild.yaml --substitutions="_IMAGE=$IMAGE" --project="$PROJECT" --region="$REGION"
PUBLIC_ACCESS=1 ./scripts/deploy-cloud-run
```

The build uses the pinned SDK release and the lockfile for its web interface. The build account needs Artifact Registry Writer on the image repository. The deployment helper attaches the Cloud SQL Unix socket, references Secret Manager and bootstraps the administrator and initial project. It prints the canonical HTTPS address. Open that address and request your email code. Each operation in the Hintstitch Server web interface and plugin checks the team account.

`PUBLIC_ACCESS=1` makes the HTTP endpoint reachable by app browsers and MCP clients. Hintstitch handles application authentication. Omit this setting for a private service protected by Cloud Run IAM. If using a custom domain for Hintstitch Server, map that domain to the service and export its canonical HTTPS origin as `HINTSTITCH_TEAM_ORIGIN` before deploying.

For optional AI follow-ups, export `HINTSTITCH_AI_URL` and, for a keyed endpoint, `HINTSTITCH_AI_KEY` when running the deployment helper. The helper stores the supplied key in Secret Manager and grants the runtime account access. For Vertex AI with the Cloud Run service account, omit the key, enable the Vertex AI API and grant that account the Vertex AI User role in the model's project. The server requests a current access token from Cloud Run's metadata service for each turn. See [endpoint examples](deployment.md#optional-ai-follow-ups). To connect assistants to finalized reports, follow the [plugin guide](plugin.md).

## 3. Connect and verify

Follow [Add feedback to React](react.md) to set the SDK server URL and register the app origin. Submit feedback, finalize it and check the team inbox. Deploy a new revision with the same database and secrets, then reopen the report and its screenshot. Cloud Run local files are disposable. The database and master key are required for recovery.

If startup fails, inspect the revision logs. Check the database URL's Unix socket, the runtime account's Cloud SQL Client role, secret access, and permission to run migrations. If the login screen works but the code does not arrive, check the relay, STARTTLS port, credentials and sender policy.

[Cloud Run connections to PostgreSQL](https://cloud.google.com/sql/docs/postgres/connect-run) · [Cloud Run service URLs and access](https://cloud.google.com/run/docs/triggering/https-request)
