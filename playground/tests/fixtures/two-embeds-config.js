import { configurePlayground } from "../../embed.js";

configurePlayground({
  workerUrl: new URL("./mock-worker.js", import.meta.url).href,
});
