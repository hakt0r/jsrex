import { fetchUser } from './api.js'

export const userName = async (id) => {
  const user = await fetchUser(id)
  return user.name
}
