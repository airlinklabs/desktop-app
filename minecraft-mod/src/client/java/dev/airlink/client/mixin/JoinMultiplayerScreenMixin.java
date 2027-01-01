package dev.airlink.client.mixin;

import dev.airlink.client.AirlinkClient;
import dev.airlink.client.screen.AirlinkServersScreen;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.multiplayer.JoinMultiplayerScreen;
import net.minecraft.client.multiplayer.ServerList;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(JoinMultiplayerScreen.class)
public abstract class JoinMultiplayerScreenMixin extends Screen {
	private JoinMultiplayerScreenMixin(Component title) {
		super(title);
	}

	/** The screen makes and loads its list in its first init. Before that there is none to add servers to. */
	@Inject(method = "init", at = @At(value = "INVOKE", target = "Lnet/minecraft/client/multiplayer/ServerList;load()V", shift = At.Shift.AFTER))
	private void airlink$addServers(CallbackInfo ci) {
		AirlinkClient.inject(airlink$list());
	}

	/** Shown again, for example after a server was added. What it draws then has no Airlink servers any more. */
	@Inject(method = "init", at = @At("HEAD"))
	private void airlink$addServersAgain(CallbackInfo ci) {
		if (airlink$list() != null) AirlinkClient.buildAgain();
	}

	@Unique
	private ServerList airlink$list() {
		return ((JoinMultiplayerScreenAccessor) (Object) this).airlink$getServers();
	}

	@Inject(method = "init", at = @At("TAIL"))
	private void airlink$addButton(CallbackInfo ci) {
		if (this.minecraft == null) return;
		this.addRenderableWidget(Button.builder(Component.literal("Airlink"), b -> this.minecraft.setScreen(new AirlinkServersScreen(this)))
			.bounds(8, 8, 78, 20)
			.build());
	}

	@Inject(method = "removed", at = @At("HEAD"))
	private void airlink$removeServers(CallbackInfo ci) {
		if (airlink$list() != null) AirlinkClient.remove(airlink$list());
	}
}
