// The quake's names: its application id per server port, the D-Bus name and object path that
// GApplication derives from it, and the window path GTK publishes for its windows; and the Ask
// window's and the session window's application ids.

const QUAKE_ID_PATTERN = /^io\.github\.mimux\.Gui\.Quake\.p([1-9][0-9]{0,4})$/;

export const QUAKE_ID_NAMESPACE = "io.github.mimux.Gui.Quake";

/** The server port in a quake application id, or null for any other id. */
export function quakePort(applicationId) {
  const match = QUAKE_ID_PATTERN.exec(applicationId ?? "");
  if (!match) {
    return null;
  }
  const port = Number(match[1]);
  return port <= 65535 ? port : null;
}

export function quakeApplicationId(port) {
  return `${QUAKE_ID_NAMESPACE}.p${port}`;
}

const ASK_ID_PATTERN = /^io\.github\.mimux\.Gui\.Ask\.p([1-9][0-9]{0,4})$/;

/** Whether `applicationId` is an Ask window's, on any port. */
export function isAskApplicationId(applicationId) {
  const match = ASK_ID_PATTERN.exec(applicationId ?? "");
  return match !== null && Number(match[1]) <= 65535;
}

/** The application id of the Ask window on the port of the quake `quakeId`, or null. */
export function askApplicationIdBeside(quakeId) {
  const port = quakePort(quakeId);
  return port === null ? null : `io.github.mimux.Gui.Ask.p${port}`;
}

/** The application id of the session window on the port of the quake `quakeId`, or null. */
export function sessionWindowApplicationIdBeside(quakeId) {
  const port = quakePort(quakeId);
  return port === null ? null : `io.github.mimux.Gui.p${port}`;
}

/** GApplication's object path for an application id. */
export function applicationObjectPath(applicationId) {
  return `/${applicationId.replaceAll(".", "/")}`;
}

/**
 * The quake the shortcuts summon: the configured port's, else the only installed quake entry,
 * else the lowest port's. `installedIds` are desktop entry ids; null when none is installed.
 */
export function defaultQuakeId({ configuredPort, installedIds }) {
  if (configuredPort > 0) {
    return quakeApplicationId(configuredPort);
  }
  const ports = installedIds
    .map((id) => quakePort(id.replace(/\.desktop$/, "")))
    .filter((port) => port !== null)
    .sort((left, right) => left - right);
  return ports.length > 0 ? quakeApplicationId(ports[0]) : null;
}
