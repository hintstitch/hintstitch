import { type FormEvent, type ReactNode } from "react";
import { useMutation } from "@tanstack/react-query";
export function Brand() {
  return (
    <div className="brand">
      <span aria-hidden="true">⌁</span>Hintstitch Server
    </div>
  );
}
export function ErrorLine({ error }: { error: Error | null }) {
  return error ? <p role="alert">{error.message}</p> : null;
}
export function Form({
  submit,
  children,
}: {
  submit: () => Promise<void>;
  children: (pending: boolean) => ReactNode;
}) {
  const action = useMutation({ mutationFn: submit });
  function handle(e: FormEvent) {
    e.preventDefault();
    if (!action.isPending) action.mutate();
  }
  return (
    <form onSubmit={handle}>
      {children(action.isPending)}
      <ErrorLine error={action.error} />
    </form>
  );
}
