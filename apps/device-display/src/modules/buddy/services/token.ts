export function consumeDisplayToken(
  location: Pick<Location, "hash" | "pathname" | "search">,
  history: Pick<History, "replaceState">,
): string {
  const match = /^#token=([a-f0-9]{64})$/i.exec(location.hash);
  if (location.hash)
    history.replaceState(null, "", location.pathname + location.search);
  return match ? match[1] : "";
}
