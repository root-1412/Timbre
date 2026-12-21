// Invalidate stale async work when a newer request starts.
export function createAsyncGuard() {
  let latest = 0;
  return {
    begin() {
      latest += 1;
      const token = latest;
      return () => token === latest;
    },
  };
}
