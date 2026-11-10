const noop = () => {}

export const createAudit = (onDeploy) => {
  if (typeof onDeploy !== 'function') return noop
  return async (event) => {
    await Promise.resolve().then(() => onDeploy(event)).catch(noop)
  }
}
