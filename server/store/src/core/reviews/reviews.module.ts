import Gen from "@ogen-technologies/gen-node";
import service from "./reviews.service";
import events from "./reviews.events";
export default Gen.createModule({ service, events });
