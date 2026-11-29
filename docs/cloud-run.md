# Run Hintstitch on Google Cloud Run

This deployment runs the Rust API, mail worker, MCP server and team dashboard in one container. Cloud SQL for PostgreSQL stores reports, images, conversations and sessions. Secret Manager holds credentials and the stable encryption key. The pilot uses one always-on instance so queued email can be sent between requests. Cloud Run, Cloud SQL, builds and image storage incur charges.

You need a Google Cloud project with billing, the gcloud CLI, Bash, Python 3 and an SMTP relay supporting STARTTLS. The deploying identity needs permission to build and deploy containers, administer the new database and secrets, and act as the runtime service account. Run the commands in Bash from the [server repository](https://github.com/hintstitch/hintstitch). Choose new resource names on first install.

## 1. Set your deployment values

```bash
export PROJECT=your-gcp-project
export REGION=europe-west4
export SERVICE=hintstitch
export SECRET_PREFIX=$SERVICE
export INSTANCE_CONNECTION_NAME="$PROJECT:$REGION:$SERVICE"
export RUNTIME_ACCOUNT="$SERVICE@$PROJECT.iam.gserviceaccount.com"
export IMAGE="$REGION-docker.pkg.dev/$PROJECT/$SERVICE/server:0.1.0"
export HINTSTITCH_ADMIN_EMAIL=you@company.example
export HINTSTITCH_PROJECT_ID=pilot
export HINTSTITCH_APP_ORIGIN=https://app.company.example
export HINTSTITCH_SMTP_HOST=smtp.company.example
export HINTSTITCH_SMTP_PORT=587
export HINTSTITCH_SMTP_USER=feedback@company.example
export HINTSTITCH_SMTP_FROM=feedback@company.example
```

## 2. Prepare infrastructure once

For an existing PostgreSQL database, grant the application's database role permission to create and migrate tables in its own database and skip the instance creation below. Use a dedicated database for each Hintstitch installation.

```bash
gcloud services enable run.googleapis.com sqladmin.googleapis.com artifactregistry.googleapis.com cloudbuild.googleapis.com secretmanager.googleapis.com iam.googleapis.com --project="$PROJECT"
gcloud artifacts repositories create "$SERVICE" --repository-format=docker --location="$REGION" --project="$PROJECT"
gcloud iam service-accounts create "$SERVICE" --project="$PROJECT"
gcloud projects add-iam-policy-binding "$PROJECT" --member="serviceAccount:$RUNTIME_ACCOUNT" --role=roles/cloudsql.client --condition=None
gcloud sql instances create "$SERVICE" --project="$PROJECT" --region="$REGION" --database-version=POSTGRES_16 --edition=ENTERPRISE --tier=db-f1-micro --availability-type=zonal --storage-size=10GB
gcloud sql databases create hintstitch --instance="$SERVICE" --project="$PROJECT"
```

Generate a dedicated database password and create the secrets once. The commands below keep the password out of shell history. Secret versions must remain available across deployments. Keep a recoverable copy of the master key with your database backups. Replacing the master key invalidates existing email challenges and encrypted outbound mail.

```bash
umask 077
secret_dir=$(mktemp -d)
openssl rand -hex 32 | tr -d '\n' > "$secret_dir/password"
printf '{"--password":"%s"}' "$(cat "$secret_dir/password")" > "$secret_dir/db-flags.json"
gcloud sql users create hintstitch --instance="$SERVICE" --project="$PROJECT" --flags-file="$secret_dir/db-flags.json"
printf 'postgresql://hintstitch:%s@localhost/hintstitch?host=/cloudsql/%s' "$(cat "$secret_dir/password")" "$INSTANCE_CONNECTION_NAME" > "$secret_dir/database"
openssl rand -base64 32 | tr -d '\n' > "$secret_dir/master"
openssl rand -hex 32 | tr -d '\n' > "$secret_dir/proxy"
read -rs -p 'SMTP password: ' smtp_password; echo
printf %s "$smtp_password" > "$secret_dir/smtp"
unset smtp_password
for name in database master proxy smtp; do
  gcloud secrets create "$SECRET_PREFIX-$name" --data-file="$secret_dir/$name" --replication-policy=automatic --project="$PROJECT"
  gcloud secrets add-iam-policy-binding "$SECRET_PREFIX-$name" --member="serviceAccount:$RUNTIME_ACCOUNT" --role=roles/secretmanager.secretAccessor --project="$PROJECT"
done
rm -r "$secret_dir"
```

The secret named `$SECRET_PREFIX-proxy` also goes on the customer app's reverse proxy. Set it as a server-side secret in that app's deployment.

## 3. Build and deploy

```bash
gcloud builds submit . --config=deploy/cloudbuild.yaml --substitutions="_IMAGE=$IMAGE" --project="$PROJECT" --region="$REGION"
PUBLIC_ACCESS=1 ./scripts/deploy-cloud-run
```

The build uses the pinned SDK release and the dashboard lockfile. The build account needs Artifact Registry Writer on the image repository. The deployment helper attaches the Cloud SQL Unix socket, references Secret Manager and bootstraps the administrator and initial project. It prints the canonical HTTPS address. Open that address and request your email code. Each operation in the dashboard and plugin checks the team account.

`PUBLIC_ACCESS=1` makes the HTTP endpoint reachable by your browser, customer proxy and MCP clients. Hintstitch handles application authentication. Omit this setting for a private service protected by Cloud Run IAM. If using a custom dashboard domain, map that domain to the service and export its canonical HTTPS origin as `HINTSTITCH_TEAM_ORIGIN` before deploying.

For AI follow-ups, set `HINTSTITCH_OLLAMA_URL` to a vision-capable Ollama service reachable from Cloud Run and `HINTSTITCH_AI_MODEL` to the installed model (default `gemma3:4b`). This deployment does not provision model inference. The widget supports finishing the report when the model is unavailable. To connect assistants to finalized reports, follow the [plugin guide](plugin.md).

## 4. Connect and verify

Follow [Add feedback to React](react.md) to install the SDK and configure your app's same-origin proxy. Submit feedback, finalize it and check the team inbox. Deploy a new revision with the same database and secrets, then reopen the report and its screenshot. Cloud Run local files are disposable. The database and master key are required for recovery.

If startup fails, inspect the revision logs. Check the database URL's Unix socket, the runtime account's Cloud SQL Client role, secret access, and permission to run migrations. If the login screen works but the code does not arrive, check the relay, STARTTLS port, credentials and sender policy.

[Cloud Run connections to PostgreSQL](https://cloud.google.com/sql/docs/postgres/connect-run) · [Cloud Run service URLs and access](https://cloud.google.com/run/docs/triggering/https-request)
