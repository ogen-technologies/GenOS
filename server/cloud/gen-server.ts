import Gen, { assertGenNodeDeclaredRuntimeVersion, assertGenNodeGeneratedRuntimeVersion } from '@gen-node';
import GenUtils from '@gen-node/utils';
import packages from './package.json';

assertGenNodeGeneratedRuntimeVersion('2.7.1', Gen.VERSION);
assertGenNodeDeclaredRuntimeVersion((packages as any).dependencies?.['@ogen-technologies/gen-node'], Gen.VERSION);
Gen.setNamespace((packages as any).namespace || packages.name);
Gen.utils.requireDotEnv();
GenUtils.mesureTime('init');

import * as AppConfig from './gen-config';
import DatabaseCloud from './src/databases/cloud.db';
import DatabaseGenCore from './src/databases/gen_core.db';
import IdentityModule from './src/core/identity/identity.module';
import PublishingModule from './src/core/publishing/publishing.module';
import PushModule from './src/core/push/push.module';
import WalletModule from './src/core/wallet/wallet.module';
import SocketServerPush from './src/sockets/push/index';
import RedisSecurity from './src/redis/security';
const GenNodeApplicationsModule = ((AppConfig as any).GEN_APPLICATIONS?.enabled === true)
    ? require('@gen-node/applications').ApplicationsModule
    : undefined;
const GenNodeRolesModule = ((AppConfig as any).GEN_ROLES?.enabled === true)
    ? require('@gen-node/roles').RolesModule
    : undefined;

try {
    Gen.init({
        behavior: (AppConfig as any).GEN_BEHAVIOR || Gen.SERVER_TYPES.MICROSERVICE,
        port: Gen.getEnv('PORT'),
        trustProxy: (AppConfig as any).GEN_TRUST_PROXY ?? false,
        security: {
            hideRouterErrorCodes: false,
            hideRouterResponseTime: false,
            hideConsoleDatas: false,
            dev: {
                bypassUnknownMiddlewares: false
            }
        },
        engines: {
            router: (AppConfig as any).GEN_ENGINE_ROUTER || Gen.ROUTER_TYPES.EXPRESS
        },
        databases: {
            cloud: DatabaseCloud,
            gen_core: DatabaseGenCore
        },
        modules: {
            ...(((AppConfig as any).GEN_APPLICATIONS?.enabled === true) ? { applications: GenNodeApplicationsModule } : {}),
            ...(((AppConfig as any).GEN_ROLES?.enabled === true) ? { roles: GenNodeRolesModule } : {}),
            identity: IdentityModule,
            publishing: PublishingModule,
            push: PushModule,
            wallet: WalletModule
        },
        redis: {
            security: RedisSecurity
        },
        sockets: {
            push: SocketServerPush
        },
        microservices: {

        },
        node: ((AppConfig as any).GEN_NODE || {}),
        admin: ((AppConfig as any).GEN_ADMIN || {}),
        applications: ((AppConfig as any).GEN_APPLICATIONS || {}),
        roles: ((AppConfig as any).GEN_ROLES || {})
    })
        .then(async (success) => {
            if (success) {
                Gen.console.log('# Server successfully started :', success);
            } else {
                Gen.console.warn('Server failed to start. Check logs for more information.');
                await Gen.shutdown('startup_failed').catch((): void => undefined);
                process.exitCode = 1;
            }
        })
        .catch(async (err) => {
            Gen.console.warn('Server failed to start. Check logs for more information.');
            console.error('Error :', err);
            await Gen.shutdown('startup_failed').catch((): void => undefined);
            process.exitCode = 1;
        });
} catch (err) {
    console.error('Error', err);
    process.exit(1);
}
