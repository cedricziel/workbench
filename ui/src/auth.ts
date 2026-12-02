/**
 * Sends the browser through the login flow, returning to the current page.
 * The server enforces auth; this only makes an expired session recoverable.
 */
export function redirectToLogin(): void {
  const current = window.location.pathname + window.location.search;
  window.location.assign(
    `/auth/login?return_to=${encodeURIComponent(current)}`,
  );
}

/** Turns a 401 into a login redirect and stops the caller. */
export function requireOk(response: Response): Response {
  if (response.status === 401) {
    redirectToLogin();
    throw new Error("your session expired; signing in again");
  }
  return response;
}
