FROM node:22-slim AS build
WORKDIR /app

# Install pnpm
RUN corepack enable && corepack prepare pnpm@9.15.0 --activate

# Copy workspace root config
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml .npmrc turbo.json ./

# Copy package manifests for all workspace packages
COPY packages/types/package.json packages/types/
COPY packages/ui/package.json packages/ui/
COPY apps/dashboard/package.json apps/dashboard/

RUN pnpm install --frozen-lockfile

# Copy source
COPY packages/ packages/
COPY apps/dashboard/ apps/dashboard/

RUN pnpm --filter @clutter/dashboard build

FROM nginx:alpine
COPY --from=build /app/apps/dashboard/dist /usr/share/nginx/html
COPY apps/dashboard/nginx.conf /etc/nginx/conf.d/default.conf
EXPOSE 80
