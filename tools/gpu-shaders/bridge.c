/* Host-only adapter for the pinned Mesa compiler API. Never linked into OGEN. */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "compiler/nir/nir.h"
#include "compiler/glsl_types.h"
#include "nir/tgsi_to_nir.h"
#include "tgsi/tgsi_text.h"
#include "pipe/p_shader_tokens.h"
#include "panfrost/midgard/midgard_compile.h"
#include "panfrost/compiler/bifrost_compile.h"
#include "panfrost/lib/pan_shader.h"
#include "pan_context.h"
#include "util/u_dynarray.h"

/* Explicit per-architecture entry points from the pinned Panfrost library. */
void pan_shader_compile_v5(nir_shader *, struct panfrost_compile_inputs *,
                           struct util_dynarray *, struct pan_shader_info *);
void pan_shader_compile_v6(nir_shader *, struct panfrost_compile_inputs *,
                           struct util_dynarray *, struct pan_shader_info *);

/* Compile-time capabilities only: no screen/device/DRM object is opened.
 * TGSI declares untyped inputs: its frontend defaults to vec4 even for I2F.
 * Native vertex fetch therefore needs the caller's explicit typed input ABI. */
struct offline_screen {
   struct pipe_screen base;
   unsigned product;
};
static int get_param(struct pipe_screen *screen, enum pipe_cap cap)
{
   switch (cap) {
   case PIPE_CAP_FS_FACE_IS_INTEGER_SYSVAL:
   case PIPE_CAP_FS_POSITION_IS_SYSVAL:
   case PIPE_CAP_FS_POINT_IS_SYSVAL:
      return ((struct offline_screen *)screen)->product == 0x6000;
   default:
      return 0;
   }
}
static int get_shader_param(struct pipe_screen *screen, enum pipe_shader_type stage,
                            enum pipe_shader_cap cap)
{
   return cap == PIPE_SHADER_CAP_INTEGERS;
}
static const void *get_options(struct pipe_screen *screen, enum pipe_shader_ir ir,
                              enum pipe_shader_type stage)
{
   return ((struct offline_screen *)screen)->product == 0x860 ?
      &midgard_nir_options : &bifrost_nir_options_v6;
}

int main(int argc, char **argv)
{
   if (argc != 5) return 2;
   char *end = NULL;
   errno = 0;
   if (strlen(argv[4]) < 3 || strlen(argv[4]) > 10 ||
       argv[4][0] != '0' || argv[4][1] != 'x') return 2;
   unsigned long mask = strtoul(argv[4], &end, 16);
   if (errno || !end || *end || mask > UINT32_MAX) return 2;
   uint32_t vertex_sint_mask = mask, vertex_input_mask = 0;
   unsigned product = !strcmp(argv[1], "t860") ? 0x860 :
                      !strcmp(argv[1], "g71") ? 0x6000 : 0;
   if (!product) return 2;
   FILE *input = fopen(argv[2], "rb");
   if (!input) return 3;
   char source[16385] = {0};
   size_t count = fread(source, 1, sizeof(source)-1, input);
   int failed = ferror(input) || count == 0 || count >= sizeof(source)-1 ||
                memchr(source, 0, count) != NULL;
   fclose(input);
   if (failed) return 3;
   struct tgsi_token *tokens = calloc(65536, sizeof(*tokens));
   if (!tokens) return 4;
   if (!tgsi_text_translate(source, tokens, 65536)) {
      fprintf(stderr, "TGSI translation or sanity check failed\n");
      free(tokens);
      return 4;
   }
   struct offline_screen screen = {
      .base = {.get_param = get_param, .get_shader_param = get_shader_param,
               .get_compiler_options = get_options},
      .product = product,
   };
   glsl_type_singleton_init_or_ref();
   nir_shader *nir = tgsi_to_nir(tokens, &screen.base, false);
   free(tokens);
   if (!nir || (nir->info.stage != MESA_SHADER_VERTEX &&
                nir->info.stage != MESA_SHADER_FRAGMENT)) return 4;
   if (nir->info.stage == MESA_SHADER_VERTEX) {
      nir_foreach_variable_with_modes(var, nir, nir_var_shader_in) {
         unsigned location = var->data.driver_location;
         if (location >= 32 || var->type != glsl_vec4_type() ||
             (vertex_input_mask & (1u << location))) return 4;
         vertex_input_mask |= 1u << location;
         if (vertex_sint_mask & (1u << location)) var->type = glsl_ivec4_type();
      }
      if (vertex_sint_mask & ~vertex_input_mask) return 4;
      nir_fixup_deref_types(nir);
      nir_validate_shader(nir, "OGEN explicit vertex input ABI");
   } else if (vertex_sint_mask) {
      return 4;
   }
   struct panfrost_compile_inputs inputs = {
      .gpu_id = product, .no_idvs = true, .no_ubo_to_push = true,
   };
   struct util_dynarray binary;
   util_dynarray_init(&binary, NULL);
   struct pan_shader_info info = {0};
   if (nir->info.stage == MESA_SHADER_FRAGMENT &&
       (nir->info.outputs_written & BITFIELD_BIT(FRAG_RESULT_COLOR)))
      nir_lower_fragcolor(nir, 1);
   pan_shader_preprocess(nir, product);
   if (nir->info.stage == MESA_SHADER_FRAGMENT) {
      panfrost_nir_remove_fragcolor_stores(nir, 1);
      if (product == 0x860) {
         enum pipe_format formats[8] = {PIPE_FORMAT_R8G8B8A8_UNORM};
         pan_lower_framebuffer(nir, formats, pan_raw_format_mask_midgard(formats), 0, false);
      }
   }
   struct panfrost_sysvals sysvals = {0};
   unsigned sysval_ubo = nir->info.num_ubos;
   panfrost_nir_lower_sysvals(nir, product == 0x860 ? 5 : 6, &sysvals);
   if (product == 0x860)
      pan_shader_compile_v5(nir, &inputs, &binary, &info);
   else
      pan_shader_compile_v6(nir, &inputs, &binary, &info);
   if (!binary.size || binary.size > 65536) return 5;
   FILE *output = fopen(argv[3], "wbx");
   if (!output) return 6;
   failed = fwrite(binary.data, 1, binary.size, output) != binary.size;
   failed |= fclose(output) != 0;
   if (failed) return 6;
   printf("{\"bytes\":%u,\"product\":%u,\"stage\":\"%s\","
          "\"work_registers\":%u,\"tls_bytes\":%u,\"wls_bytes\":%u,\"first_tag\":%u,"
          "\"ubo_count\":%u,\"sampler_count\":%u,\"attribute_count\":%u,"
          "\"vertex_input_mask\":%u,\"vertex_sint_mask\":%u,"
          "\"sysval_ubo\":%u,\"sysvals\":[",
          binary.size, product, nir->info.stage == MESA_SHADER_VERTEX ? "vertex" : "fragment",
          info.work_reg_count, info.tls_size, info.wls_size,
          product == 0x860 ? info.midgard.first_tag : 0,
          info.ubo_count, info.sampler_count, info.attribute_count,
          vertex_input_mask, vertex_sint_mask, sysval_ubo);
   for (unsigned i = 0; i < sysvals.sysval_count; ++i)
      printf("%s%u", i ? "," : "", sysvals.sysvals[i]);
   /* Native descriptors need compiler-selected preloads and output formats;
    * guessing them from the TGSI or machine-code size is not an ABI. Keep this
    * host metadata separate from any permission to execute a shader in OGEN. */
   printf("],\"native\":{\"schema\":1,\"preload\":[%u,%u],"
          "\"texture_count\":%u,\"push_count\":%u,\"ubo_mask\":%u,"
          "\"contains_barrier\":%s,\"writes_global\":%s,\"varying_inputs\":[",
          (unsigned)info.preload, (unsigned)(info.preload >> 32),
          info.texture_count, info.push.count, info.ubo_mask,
          info.contains_barrier ? "true" : "false",
          info.writes_global ? "true" : "false");
   for (unsigned i = 0; i < info.varyings.input_count; ++i)
      printf("%s[%u,%u]", i ? "," : "", info.varyings.input[i].location,
             info.varyings.input[i].format);
   printf("],\"varying_outputs\":[");
   for (unsigned i = 0; i < info.varyings.output_count; ++i)
      printf("%s[%u,%u]", i ? "," : "", info.varyings.output[i].location,
             info.varyings.output[i].format);
   printf("],\"fragment\":");
   if (nir->info.stage == MESA_SHADER_FRAGMENT)
      printf("{\"writes_depth\":%s,\"writes_stencil\":%s,\"writes_coverage\":%s,"
             "\"can_discard\":%s,\"sample_shading\":%s,\"outputs_written\":%u}",
             info.fs.writes_depth ? "true" : "false",
             info.fs.writes_stencil ? "true" : "false",
             info.fs.writes_coverage ? "true" : "false",
             info.fs.can_discard ? "true" : "false",
             info.fs.sample_shading ? "true" : "false", (unsigned)info.fs.outputs_written);
   else
      printf("null");
   printf(",\"blend\":[");
   if (product == 0x6000 && nir->info.stage == MESA_SHADER_FRAGMENT)
      for (unsigned i = 0; i < 8; ++i)
         printf("%s{\"type\":%u,\"format\":%u,\"return_offset\":%u}",
                i ? "," : "", info.bifrost.blend[i].type,
                info.bifrost.blend[i].format, info.bifrost.blend[i].return_offset);
   printf("]}}\n");
   util_dynarray_fini(&binary);
   ralloc_free(nir);
   glsl_type_singleton_decref();
   return 0;
}
