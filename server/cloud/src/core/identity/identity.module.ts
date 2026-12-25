import Gen from "@ogen-technologies/gen-node";
import service from "./identity.service";
import events from "./identity.events";
export default Gen.createModule({ service, events });
