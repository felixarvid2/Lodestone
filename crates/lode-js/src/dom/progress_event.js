(function(ensure){
    return function progressEvent(type,loaded=0,total=0){return ensure()(type,loaded,total)};
})
