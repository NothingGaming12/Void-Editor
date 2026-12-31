// Starts the site with settings from the environment.

import { readConfig } from "./config.mjs";
import { createApp } from "./app.mjs";

let config;
try {
  config = readConfig(process.env);
} catch (e) {
  console.error(e.message);
  process.exit(1);
}
const app = createApp(config);
app.server.listen(config.port, config.host, () => {
  console.log(`Void Community is listening on ${config.host}:${config.port} for ${config.origin}`);
  if (!config.trustedProxies.length) console.warn("TRUSTED_PROXIES is empty: every visitor through a proxy counts as one.");
});
for (const signal of ["SIGINT", "SIGTERM"])
  process.once(signal, () => {
    app.close().then(() => process.exit(0));
  });
