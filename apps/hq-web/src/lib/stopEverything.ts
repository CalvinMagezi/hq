import { hqJson } from './hqAuth'

/** What one press took back, as counts. The server never sends a path, a command or a helper's name. */
export interface StopEverythingReport {
  commands: number
  folders: number
  sandbox_grants: number
  standing_rules: number
  unsandboxed: number
  declined: number
  helpers_stopped: number
  /** What could not be done, in words; empty when every step went through. */
  failed: string[]
}

export interface StopEverythingResult {
  report: StopEverythingReport
  /** One plain sentence saying what was done, written by the server, the same line the Inbox gets. */
  summary: string
}

export const stopEverythingApi = {
  /** Takes back every permission, declines what waits, ends sandbox-off approvals and stops every helper. No options: nothing is kept. */
  press: (): Promise<StopEverythingResult> => hqJson('/api/stop-everything', 'POST'),
}

/** Whether every step went through. */
export const stopComplete = (r: StopEverythingResult): boolean => r.report.failed.length === 0
