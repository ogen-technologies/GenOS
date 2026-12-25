import Gen from "@ogen-technologies/gen-node";
import service from "./push.service";
import events from "./push.events";
export default Gen.createModule({ service, events });
