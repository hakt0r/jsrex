import { list_docs, read_doc } from '../docs.js'
import { error, text } from '../result.js'

const the_error = (value) => value

const docs_tool = async (params, state) => {
  const topic = params.topic
  if (typeof topic === 'string' && topic.trim() !== '') {
    const content = await read_doc(state.options, topic).catch(the_error)
    return content instanceof Error ? error(content.message) : text(content)
  }
  const docs = await list_docs(state.options).catch(the_error)
  if (docs instanceof Error) return error(docs.message)
  if (docs.length === 0) return error('no docs found under ' + state.options.root + '/docs')
  return text(docs.map((doc) => doc.name).join('\n'))
}

export const docs_tools = [
  {
    schema: {
      name: 'jsrex_docs',
      description:
        'List the jsrex documentation, or read one API page (for example api/net, api/signals, guides/streaming).',
      inputSchema: {
        type: 'object',
        properties: {
          topic: { type: 'string', description: 'a docs path without the .md suffix; omit to list' },
        },
        additionalProperties: false,
      },
    },
    run: docs_tool,
  },
]
