import type { TRootModule, TRootServices, TMicroserviceRuntime } from '@gen-node/types';
import { ApplicationsModule as GenNodeApplicationsModule } from '@gen-node/applications';
import { RolesModule as GenNodeRolesModule } from '@gen-node/roles';
import type { AgentDetails } from 'express-useragent';
import IdentityModule from './src/core/identity/identity.module';
import PublishingModule from './src/core/publishing/publishing.module';
import PushModule from './src/core/push/push.module';
import WalletModule from './src/core/wallet/wallet.module';
import type SocketServerPush from './src/sockets/push/index';
import type RedisSecurity from './src/redis/security';
import type DatabaseCloud from './src/databases/cloud.db';
import type DatabaseGenCore from './src/databases/gen_core.db';

type GenModuleIdentity = typeof IdentityModule;

type GenModulePublishing = typeof PublishingModule;

type GenModulePush = typeof PushModule;

type GenModuleWallet = typeof WalletModule;
declare module '@gen-node/types' {
    interface GenNode {
        _root: TRootModule;
        [moduleKey: string]: any;
        applications: typeof GenNodeApplicationsModule;
        roles: typeof GenNodeRolesModule;
        identity: GenModuleIdentity;
        publishing: GenModulePublishing;
        push: GenModulePush;
        wallet: GenModuleWallet;
        sockets: {
            push: typeof SocketServerPush;
        };
        redis: {
            security: typeof RedisSecurity;
        };
        microservices: {
            [serviceName: string]: TMicroserviceRuntime<string, Record<string, any>>;
        };
        services: TRootServices;
        databases: {
            cloud: typeof DatabaseCloud;
            gen_core: typeof DatabaseGenCore;
        };
    }
}

declare module 'express-serve-static-core' {
    interface Request {
        useragent?: AgentDetails
    }
}