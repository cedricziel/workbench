/**
 * Whether the repository reference is an absolute http(s) URL. The server
 * sends the public git URL when it has one and the host-free `owner/repo`
 * otherwise; only the former can be followed.
 */
export function isWebUrl(value: string): boolean {
  try {
    const { protocol } = new URL(value);
    return protocol === "http:" || protocol === "https:";
  } catch {
    return false;
  }
}

/** The "repository" label, linked only when the reference can be opened. */
export function RepositoryLink({
  reference,
  className,
}: {
  reference: string;
  className?: string;
}) {
  if (!isWebUrl(reference)) {
    return (
      <span className={className} title={reference}>
        repository
      </span>
    );
  }
  return (
    <a className={className} href={reference} target="_blank" rel="noreferrer">
      repository
    </a>
  );
}
