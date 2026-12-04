// The OTel plugin ships from the `/config` subpath so users can
// `import { otelPlugin } from "@visulima/vis/config"`. It is exported from here rather than from
// `./config`, which the CLI loads on every start and which must not pull in the tracing library.
export type { OtelPluginOptions } from "../plugins/otel";
export { otelPlugin } from "../plugins/otel";
export type { FingerprintContributor, VisHooks, VisPlugin } from "./config";
export type { VisConfig, VisTaskConfig } from "./config";
export {
    applyDefaults,
    CONFIG_FILES,
    defineConfig,
    definePlugin,
    defineTaskConfig,
    findVisConfigFile,
    findVisTaskConfigFile,
    loadVisConfig,
    loadVisTaskConfig,
    SECURITY_DEFAULTS,
    TASK_CONFIG_FILES,
} from "./config";
