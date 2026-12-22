/** Runs `load` one at a time. A call made while it runs gets one more run
 *  afterwards, shared by everyone who asked meanwhile, so no caller is handed a
 *  result read before its own change. */
export function singleFlight(load: () => Promise<void>): () => Promise<void> {
  let running: Promise<void> | null = null;
  let next: Promise<void> | null = null;

  const start = () => {
    next = null;
    running = load().finally(() => {
      running = null;
    });
    return running;
  };

  return () => {
    if (next) return next;
    if (!running) return start();
    next = running.then(start, start);
    return next;
  };
}
