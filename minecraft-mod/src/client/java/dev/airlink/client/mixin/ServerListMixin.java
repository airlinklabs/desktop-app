package dev.airlink.client.mixin;

import dev.airlink.client.AirlinkClient;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.ServerList;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.util.List;

/** Keeps the Airlink servers out of servers.dat when the person adds, changes or moves servers of their own. */
@Mixin(ServerList.class)
public abstract class ServerListMixin {
	@Unique
	private List<ServerData> airlink$hidden = List.of();

	@Inject(method = "save", at = @At("HEAD"))
	private void airlink$hide(CallbackInfo ci) {
		this.airlink$hidden = AirlinkClient.hide((ServerList) (Object) this);
	}

	@Inject(method = "save", at = @At("RETURN"))
	private void airlink$show(CallbackInfo ci) {
		for (ServerData d : this.airlink$hidden) ((ServerList) (Object) this).add(d, false);
		this.airlink$hidden = List.of();
	}
}
