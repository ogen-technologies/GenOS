import type { TRootModule, TRootServices, TMicroserviceRuntime } from '@gen-node/types';
import { ApplicationsModule as GenNodeApplicationsModule } from '@gen-node/applications';
import { RolesModule as GenNodeRolesModule } from '@gen-node/roles';
import type { AgentDetails } from 'express-useragent';
import CatalogModule from './src/core/catalog/catalog.module';
import LegacyModule from './src/core/legacy/legacy.module';
import PublishersModule from './src/core/publishers/publishers.module';
import PublishingModule from './src/core/publishing/publishing.module';
import ReviewsModule from './src/core/reviews/reviews.module';
import SystemModule from './src/core/system/system.module';
import type RedisSecurity from './src/redis/security';
import type DatabaseGenCore from './src/databases/gen_core.db';
import type DatabaseStore from './src/databases/store.db';
type Services = typeof import('./src/services/index');

type GenModuleCatalog = typeof CatalogModule;

type GenModuleLegacy = typeof LegacyModule;

type GenModulePublishers = typeof PublishersModule;

type GenModulePublishing = typeof PublishingModule;

type GenModuleReviews = typeof ReviewsModule;

type GenModuleSystem = typeof SystemModule;
declare module '@gen-node/types' {
    interface GenNode {
        _root: TRootModule;
        [moduleKey: string]: any;
        applications: typeof GenNodeApplicationsModule;
        roles: typeof GenNodeRolesModule;
        catalog: GenModuleCatalog;
        legacy: GenModuleLegacy;
        publishers: GenModulePublishers;
        publishing: GenModulePublishing;
        reviews: GenModuleReviews;
        system: GenModuleSystem;
        sockets: {
        };
        redis: {
            security: typeof RedisSecurity;
        };
        microservices: {
            [serviceName: string]: TMicroserviceRuntime<string, Record<string, any>>;
        };
        services: TRootServices & Services;
        databases: {
            gen_core: typeof DatabaseGenCore;
            store: typeof DatabaseStore;
        };
    }
}

declare module 'express-serve-static-core' {
    interface Request {
        useragent?: AgentDetails
    }
}