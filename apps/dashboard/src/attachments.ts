export const attachmentTypes = ".png,.jpg,.jpeg,.webp,.pdf,.docx,.xlsx,.txt,.csv";
export const attachmentHint = "PNG, JPEG, WebP, PDF, DOCX, XLSX, TXT or CSV. Up to 5 files, 10 MiB each, 20 MiB total. Files are shared as originals.";

export function selectionError(files: File[]): string | undefined {
  if (files.length > 5) return "Choose at most five files.";
  for (const file of files) {
    if (!/\.(png|jpe?g|webp|pdf|docx|xlsx|txt|csv)$/i.test(file.name))
      return "Unsupported file type: " + file.name;
    if (!file.size || file.size > 10 * 1024 * 1024)
      return "Choose a nonempty file of at most 10 MiB: " + file.name;
  }
  if (files.reduce((sum, f) => sum + f.size, 0) > 20 * 1024 * 1024)
    return "Choose files totaling at most 20 MiB.";
}
