/** An error with a code. The words for it are in errors.ts. */
export class ApiError extends Error {
  readonly status: number
  readonly code: string
  readonly params: Record<string, any>
  constructor(status: number, code: string, params: Record<string, any> = {}) {
    super(code)
    this.status = status
    this.code = code
    this.params = params
  }
}
