import init, { render_diagram } from './agentaps-mermaid.js';

let ready;

self.onmessage = async ({ data: { source, dark }, ports: [reply] }) => {
  try {
    await (ready ??= init().catch(error => {
      ready = undefined;
      throw error;
    }));
    const png = render_diagram(source, dark);
    if (png) reply.postMessage(png, [png.buffer]);
    else reply.postMessage(null);
  } catch {
    reply.postMessage(null);
  } finally {
    reply.close();
  }
};
