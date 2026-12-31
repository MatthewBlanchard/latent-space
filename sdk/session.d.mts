export function openSession(target: string): Promise<{
  call(method: string, args: unknown[]): Promise<unknown>;
  close(): void;
}>;
